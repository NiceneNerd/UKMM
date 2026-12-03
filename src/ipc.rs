//! Reliable local IPC for command-line one-click installs and mod paths.
//!
//! UDP `connect` does not prove that another process is listening. This
//! transport therefore treats a successful bind as the authoritative proof of
//! ownership and requires an explicit acknowledgement before a sender exits.
//!
//! The structured protocol is authenticated with a per-user capability stored
//! in the UKMM config directory. This prevents an unrelated local process from
//! injecting requests or forging an acknowledgement. Processes running as the
//! same user are outside the threat boundary: they can already read the user's
//! UKMM configuration. Legacy raw messages remain accepted for compatibility
//! with older launchers, but cannot provide the same guarantees because they
//! have neither an id nor an acknowledgement.

use std::{
    collections::{HashSet, VecDeque},
    hash::Hasher,
    io::{self, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    path::{Path, PathBuf},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use anyhow_ext::{Context, Result};
use flume::{Receiver, Sender, TrySendError, bounded};
use serde::{Deserialize, Serialize};
use uk_app::host::oneclick::IpcMessage;

/// The loopback address used for local frontend IPC.
pub const ADDRESS: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 6666));

/// Version of the JSON envelope. This changes only when the envelope itself
/// becomes incompatible; semantic changes use [`PROTOCOL_VERSION`].
const WIRE_VERSION: u32 = 1;

/// Version of the request/response semantics.
const PROTOCOL_VERSION: u32 = 1;

const MAX_DATAGRAM_SIZE: usize = 64 * 1024;
const MAX_RECENT_REQUESTS: usize = 1024;
const MAX_QUEUED_MESSAGES: usize = 256;
const ACK_TIMEOUT: Duration = Duration::from_secs(2);
const ACK_RETRY_INTERVAL: Duration = Duration::from_millis(50);
const BIND_RETRY_TIMEOUT: Duration = Duration::from_secs(10);
const REPLACEMENT_BIND_RETRY_TIMEOUT: Duration = Duration::from_secs(30);
const BIND_RETRY_INTERVAL: Duration = Duration::from_millis(50);

const AUTH_KEY_LENGTH: usize = 32;
const AUTH_TAG_LENGTH: usize = 16;
const AUTH_KEY_FILE: &str = "ipc.key";
const DEDUP_FILE: &str = "ipc.dedup";
const DEDUP_BLOCKED_SUFFIX: &str = ".blocked";
const DEDUP_QUARANTINE_SUFFIX: &str = ".corrupt";

/// Environment marker used by a restart replacement process.
///
/// The marker is intentionally outside the public `uk-app` API: the domain
/// layer stays frontend-agnostic, while the root IPC transport and the GPUI
/// frontend agree on this private startup detail.
pub(crate) const REPLACEMENT_ENV: &str = "UKMM_IPC_REPLACEMENT";
const REQUEST_PROOF_DOMAIN: u64 = 0x554d_4d49_5043_0001;
const RESPONSE_PROOF_DOMAIN: u64 = 0x554d_4d49_5043_0002;

/// The outcome of preparing IPC for a frontend session.
pub enum Prepared {
    /// This process owns the interface and should start its frontend.
    Local {
        /// Messages delivered to the local frontend.
        messages: Receiver<IpcMessage>,
        /// A recovery diagnostic that the startup path should make visible.
        warning:  Option<String>,
    },
    /// Another process accepted the command-line request.
    Forwarded,
    /// Another compatible UKMM instance already owns the interface.
    Existing,
    /// The interface could not be claimed and no request was safely accepted.
    Unavailable(String),
}

/// How startup should acquire the local IPC endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupMode {
    /// An ordinary launch may detect and forward to an existing owner.
    Normal,
    /// A launch with a session-only mode override must not forward its
    /// request to an owner that cannot honor the override.
    LocalOnly,
    /// A restart replacement waits for the previous owner to release the
    /// endpoint instead of mistaking that owner for a long-lived instance.
    Replacement,
}

/// Identifies a request independently of the process that sent it.
///
/// Both values are random rather than sequential: a local process must not be
/// able to guess a live request id and suppress it as a duplicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct RequestId {
    sender:  u128,
    request: u128,
}

/// The semantic payload carried by a structured request.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind")]
enum RequestPayload {
    Deliver { message: IpcMessage },
    Probe,
}

/// The signed portion of a request.
#[derive(Debug, Serialize)]
struct RequestBody<'a> {
    wire_version: u32,
    protocol_version: u32,
    id: RequestId,
    payload: &'a serde_json::Value,
}

/// A structured IPC request.
#[derive(Debug, Serialize, Deserialize)]
struct Request {
    wire_version: u32,
    protocol_version: u32,
    id: RequestId,
    /// Keeping the payload as JSON lets a receiver reject an incompatible
    /// protocol version before it needs to understand the payload variant.
    payload: serde_json::Value,
    proof: [u8; AUTH_TAG_LENGTH],
}

impl Request {
    fn new(auth: &AuthKey, payload: RequestPayload) -> Result<Self> {
        let id = RequestId {
            sender:  random_u128()?,
            request: random_u128()?,
        };
        let payload = serde_json::to_value(payload).context("Failed to encode the IPC payload")?;
        let body = RequestBody {
            wire_version: WIRE_VERSION,
            protocol_version: PROTOCOL_VERSION,
            id,
            payload: &payload,
        };
        let body = serde_json::to_vec(&body).context("Failed to encode the IPC request")?;
        Ok(Self {
            wire_version: WIRE_VERSION,
            protocol_version: PROTOCOL_VERSION,
            id,
            payload,
            proof: auth.proof(REQUEST_PROOF_DOMAIN, &body),
        })
    }

    fn verify(&self, auth: &AuthKey) -> Result<bool> {
        let body = RequestBody {
            wire_version: self.wire_version,
            protocol_version: self.protocol_version,
            id: self.id,
            payload: &self.payload,
        };
        let body = serde_json::to_vec(&body).context("Failed to encode the IPC request")?;
        Ok(auth.verify(REQUEST_PROOF_DOMAIN, &body, &self.proof))
    }
}

/// The result reported by the endpoint owner.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
enum ResponseOutcome {
    Accepted,
    Incompatible {
        // Keep the historical field names on the wire for compatibility with
        // older peers. New responses put the endpoint's supported versions in
        // these fields; senders use the response envelope, which always
        // carries the endpoint's versions.
        #[serde(rename = "requested_wire")]
        supported_wire:     u32,
        #[serde(rename = "requested_protocol")]
        supported_protocol: u32,
    },
    Rejected,
}

/// The signed portion of a response.
#[derive(Debug, Serialize)]
struct ResponseBody<'a> {
    wire_version: u32,
    protocol_version: u32,
    owner: u128,
    id: RequestId,
    outcome: &'a ResponseOutcome,
}

/// An explicit acknowledgement (or rejection) for a structured request.
#[derive(Debug, Serialize, Deserialize)]
struct Response {
    wire_version: u32,
    protocol_version: u32,
    /// A random identity for this particular endpoint owner.
    owner: u128,
    id: RequestId,
    outcome: ResponseOutcome,
    proof: [u8; AUTH_TAG_LENGTH],
}

impl Response {
    fn new(auth: &AuthKey, owner: u128, id: RequestId, outcome: ResponseOutcome) -> Result<Self> {
        let response = Self {
            wire_version: WIRE_VERSION,
            protocol_version: PROTOCOL_VERSION,
            owner,
            id,
            outcome,
            proof: [0; AUTH_TAG_LENGTH],
        };
        let body = ResponseBody {
            wire_version: response.wire_version,
            protocol_version: response.protocol_version,
            owner: response.owner,
            id: response.id,
            outcome: &response.outcome,
        };
        let body = serde_json::to_vec(&body).context("Failed to encode the IPC response")?;
        Ok(Self {
            proof: auth.proof(RESPONSE_PROOF_DOMAIN, &body),
            ..response
        })
    }

    fn verify(&self, auth: &AuthKey) -> Result<bool> {
        let body = ResponseBody {
            wire_version: self.wire_version,
            protocol_version: self.protocol_version,
            owner: self.owner,
            id: self.id,
            outcome: &self.outcome,
        };
        let body = serde_json::to_vec(&body).context("Failed to encode the IPC response")?;
        Ok(auth.verify(RESPONSE_PROOF_DOMAIN, &body, &self.proof))
    }
}

/// A per-user capability used to authenticate requests and acknowledgements.
#[derive(Clone)]
struct AuthKey([u8; AUTH_KEY_LENGTH]);

impl AuthKey {
    fn random() -> Result<Self> {
        Ok(Self(random_bytes::<AUTH_KEY_LENGTH>()?))
    }

    /// Computes a domain-separated, keyed proof.
    ///
    /// SipHash is a keyed pseudorandom function. Two independently domain-
    /// separated 64-bit tags give the local capability 128 bits of proof
    /// strength without adding another dependency to the root binary.
    fn proof(&self, domain: u64, message: &[u8]) -> [u8; AUTH_TAG_LENGTH] {
        let mut key0 = [0; 8];
        let mut key1 = [0; 8];
        key0.copy_from_slice(&self.0[..8]);
        key1.copy_from_slice(&self.0[8..16]);
        let first = keyed_tag(
            u64::from_le_bytes(key0),
            u64::from_le_bytes(key1),
            domain,
            message,
        );
        let second = keyed_tag(
            u64::from_le_bytes(key1),
            u64::from_le_bytes(key0),
            domain ^ 0xa5a5_5a5a_a5a5_5a5a,
            message,
        );
        let mut proof = [0; AUTH_TAG_LENGTH];
        proof[..8].copy_from_slice(&first.to_le_bytes());
        proof[8..].copy_from_slice(&second.to_le_bytes());
        proof
    }

    fn verify(&self, domain: u64, message: &[u8], proof: &[u8; AUTH_TAG_LENGTH]) -> bool {
        let expected = self.proof(domain, message);
        let mut difference = 0u8;
        for (expected, actual) in expected.iter().zip(proof) {
            difference |= expected ^ actual;
        }
        difference == 0
    }
}

/// Computes one keyed SipHash tag.
#[allow(deprecated)]
fn keyed_tag(key0: u64, key1: u64, domain: u64, message: &[u8]) -> u64 {
    let mut hasher = std::hash::SipHasher::new_with_keys(key0, key1);
    hasher.write_u64(domain);
    hasher.write_u64(message.len() as u64);
    hasher.write(message);
    hasher.finish()
}

/// Generates cryptographically secure random bytes using rustls' provider.
fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    static PROVIDER: OnceLock<rustls::crypto::CryptoProvider> = OnceLock::new();
    let provider = PROVIDER.get_or_init(rustls::crypto::aws_lc_rs::default_provider);
    let mut bytes = [0; N];
    provider
        .secure_random
        .fill(&mut bytes)
        .map_err(|_| anyhow_ext::anyhow!("The operating system random-number generator failed"))?;
    Ok(bytes)
}

fn random_u128() -> Result<u128> {
    Ok(u128::from_le_bytes(random_bytes::<16>()?))
}

/// Loads the per-user IPC capability, creating it atomically when necessary.
fn load_or_create_auth_key(path: &Path) -> Result<AuthKey> {
    if let Some(parent) = path.parent() {
        fs_err::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create the IPC capability directory {}",
                parent.display()
            )
        })?;
    }

    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match fs_err::read(path) {
            Ok(bytes) if bytes.len() == AUTH_KEY_LENGTH => {
                let mut key = [0; AUTH_KEY_LENGTH];
                key.copy_from_slice(&bytes);
                ensure_private_permissions(path)?;
                return Ok(AuthKey(key));
            }
            Ok(bytes) => {
                if Instant::now() >= deadline {
                    return Err(anyhow_ext::anyhow!(
                        "The IPC capability file {} has an invalid length ({} bytes)",
                        path.display(),
                        bytes.len()
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let key = AuthKey::random()?;
                match create_auth_key_file(path, &key) {
                    Ok(()) => return Ok(key),
                    // Another first-launch process won the create race. Read
                    // the capability it wrote instead of using a different key.
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => {
                        return Err(anyhow_ext::Error::from(error).context(format!(
                            "Failed to create the IPC capability file {}",
                            path.display()
                        )));
                    }
                }
            }
            Err(error) => {
                return Err(anyhow_ext::Error::from(error).context(format!(
                    "Failed to read the IPC capability file {}",
                    path.display()
                )));
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Syncs a file's parent directory so a rename or creation is durable.
#[cfg(unix)]
fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs_err::File::open(parent)?.sync_all()
}

/// Syncs a file's parent directory where directory syncing is supported.
#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> io::Result<()> {
    Ok(())
}

fn create_auth_key_file(path: &Path, key: &AuthKey) -> io::Result<()> {
    let mut options = fs_err::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use fs_err::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut file = options.open(path)?;
    if let Err(error) = file
        .write_all(&key.0)
        .and_then(|()| file.sync_all())
        .and_then(|()| sync_parent(path))
    {
        drop(file);
        let _ = fs_err::remove_file(path);
        return Err(error);
    }
    Ok(())
}

#[cfg(unix)]
fn ensure_private_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let metadata = fs_err::metadata(path).with_context(|| {
        format!(
            "Failed to inspect the IPC capability file {}",
            path.display()
        )
    })?;
    let mut permissions = metadata.permissions();
    if permissions.mode() & 0o077 != 0 {
        permissions.set_mode(0o600);
        fs_err::set_permissions(path, permissions).with_context(|| {
            format!(
                "Failed to restrict permissions on the IPC capability file {}",
                path.display()
            )
        })?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn ensure_private_permissions(_path: &Path) -> Result<()> {
    // The user's config directory supplies the per-user ACL on Windows.
    Ok(())
}

fn default_auth_key_path() -> PathBuf {
    uk_app::model::Settings::config_dir().join(AUTH_KEY_FILE)
}

/// The per-user journal of recently accepted IPC request ids.
fn default_dedup_path() -> PathBuf {
    uk_app::model::Settings::config_dir().join(DEDUP_FILE)
}

/// Whether a failed request could have reached the receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestFailureKind {
    /// The request was not sent at all.
    NotSent,
    /// The receiver explicitly rejected the request without accepting it.
    Rejected,
    /// The request was sent, but no definitive response was received.
    Ambiguous,
}

/// A request failure, including whether the receiver could have seen it.
#[derive(Debug)]
struct RequestFailure {
    error: anyhow_ext::Error,
    kind:  RequestFailureKind,
}

impl RequestFailure {
    fn not_sent(error: anyhow_ext::Error) -> Self {
        Self {
            error,
            kind: RequestFailureKind::NotSent,
        }
    }

    fn rejected(error: anyhow_ext::Error) -> Self {
        Self {
            error,
            kind: RequestFailureKind::Rejected,
        }
    }

    fn ambiguous(error: anyhow_ext::Error) -> Self {
        Self {
            error,
            kind: RequestFailureKind::Ambiguous,
        }
    }
}

/// Controls acknowledgement behaviour for deterministic tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AckBehavior {
    Always,
    Never,
    /// Drop the first acknowledgement, then acknowledge retries normally.
    DropFirst,
}

/// A bound local IPC endpoint.
struct Listener {
    socket:   UdpSocket,
    sender:   Sender<IpcMessage>,
    receiver: Receiver<IpcMessage>,
    auth:     AuthKey,
    owner:    u128,
    recent:   RecentRequests,
    warning:  Option<String>,
}

impl Listener {
    fn bind(address: SocketAddr, auth: AuthKey) -> Result<Self> {
        let socket = UdpSocket::bind(address)
            .with_context(|| format!("Failed to bind the local IPC endpoint at {address}"))?;
        let (sender, receiver) = bounded(MAX_QUEUED_MESSAGES);
        Ok(Self {
            socket,
            sender,
            receiver,
            auth,
            owner: random_u128()?,
            recent: RecentRequests::default(),
            warning: None,
        })
    }

    fn bind_with_dedup(
        address: SocketAddr,
        auth: AuthKey,
        dedup_path: Option<PathBuf>,
    ) -> Result<Self> {
        // Binding is the authoritative handoff point. Load the journal only
        // after this listener owns the endpoint, so a predecessor that accepts
        // a request while a replacement is waiting cannot be overwritten by a
        // stale snapshot taken before the handoff.
        let mut listener = Self::bind(address, auth)?;
        listener.recent = RecentRequests::load(dedup_path);
        listener.warning = listener.recent.diagnostic.clone();
        Ok(listener)
    }

    fn spawn(self, initial: Option<IpcMessage>) -> Result<Receiver<IpcMessage>> {
        self.spawn_with_ack(initial, AckBehavior::Always)
    }

    fn spawn_local(self, initial: Option<IpcMessage>) -> Result<Prepared> {
        let warning = self.warning.clone();
        let messages = self.spawn(initial)?;
        Ok(Prepared::Local { messages, warning })
    }

    fn spawn_with_ack(
        self,
        initial: Option<IpcMessage>,
        acknowledge: AckBehavior,
    ) -> Result<Receiver<IpcMessage>> {
        if let Some(message) = initial {
            self.sender.try_send(message).map_err(|error| {
                anyhow_ext::anyhow!("Failed to queue the command-line IPC message: {error}")
            })?;
        }

        let Listener {
            socket,
            sender,
            receiver,
            auth,
            owner,
            recent,
            warning: _,
        } = self;
        thread::Builder::new()
            .name("ukmm-ipc-listener".into())
            .spawn(move || listen(socket, sender, auth, owner, recent, acknowledge))
            .context("Failed to start the IPC listener thread")?;
        Ok(receiver)
    }
}

/// Remembers recently processed request ids so retries are exactly-once.
///
/// The ids are also persisted in the per-user configuration directory. A
/// restart replacement therefore keeps the same deduplication set as the
/// process it replaces, even when the first acknowledgement was lost.
#[derive(Clone, Default)]
struct RecentRequests {
    order: VecDeque<RequestId>,
    ids: HashSet<RequestId>,
    path: Option<PathBuf>,
    blocked: bool,
    diagnostic: Option<String>,
}

impl RecentRequests {
    /// Loads a persisted deduplication set, if one was configured.
    ///
    /// A damaged journal is quarantined and command delivery is blocked. The
    /// frontend can still start, but accepting a command with an unknown
    /// deduplication history could execute a request twice.
    fn load(path: Option<PathBuf>) -> Self {
        let Some(path) = path else {
            return Self::default();
        };
        let blocked_path = suffixed_path(&path, DEDUP_BLOCKED_SUFFIX);
        let blocked = blocked_path.exists();
        let bytes = match fs_err::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let diagnostic = blocked.then(|| {
                    format!(
                        "Structured IPC command delivery is disabled because the blocked-delivery \
                         marker {} exists. Remove that marker only after verifying the \
                         quarantined request journal.",
                        blocked_path.display()
                    )
                });
                return Self {
                    path: Some(path),
                    blocked,
                    diagnostic,
                    ..Self::default()
                };
            }
            Err(error) => {
                let reason = anyhow_ext::Error::from(error).context(format!(
                    "Failed to read the IPC request journal {}",
                    path.display()
                ));
                let diagnostic = recover_invalid_journal(&path, &blocked_path, &reason);
                return Self {
                    path: Some(path),
                    blocked: true,
                    diagnostic: Some(diagnostic),
                    ..Self::default()
                };
            }
        };
        let persisted = match serde_json::from_slice::<Vec<RequestId>>(&bytes) {
            Ok(persisted) => persisted,
            Err(error) => {
                let reason = anyhow_ext::Error::from(error).context(format!(
                    "Failed to decode the IPC request journal {}",
                    path.display()
                ));
                let diagnostic = recover_invalid_journal(&path, &blocked_path, &reason);
                return Self {
                    path: Some(path),
                    blocked: true,
                    diagnostic: Some(diagnostic),
                    ..Self::default()
                };
            }
        };

        let mut recent = Self {
            path: Some(path),
            blocked,
            diagnostic: blocked.then(|| {
                format!(
                    "Structured IPC command delivery is disabled because the blocked-delivery \
                     marker {} exists. Remove that marker only after verifying the quarantined \
                     request journal.",
                    blocked_path.display()
                )
            }),
            ..Self::default()
        };
        for id in persisted {
            recent.insert_in_memory(id);
        }
        recent
    }

    fn contains(&self, key: RequestId) -> bool {
        self.ids.contains(&key)
    }

    /// Records a request key and returns whether it was new.
    ///
    /// When a journal is configured, the new id is persisted before the
    /// in-memory set is changed. A persistence failure therefore leaves both
    /// the current owner and its successors able to retry the request safely.
    fn insert(&mut self, key: RequestId) -> Result<bool> {
        if self.contains(key) {
            return Ok(false);
        }
        let Some(path) = &self.path else {
            self.insert_in_memory(key);
            return Ok(true);
        };

        let mut order = self.order.clone();
        order.push_back(key);
        while order.len() > MAX_RECENT_REQUESTS {
            order.pop_front();
        }
        persist_order(path, &order)?;
        self.order = order;
        self.ids = self.order.iter().copied().collect();
        Ok(true)
    }

    /// Records a request id in memory and applies the bounded-history rule.
    fn insert_in_memory(&mut self, key: RequestId) -> bool {
        if !self.ids.insert(key) {
            return false;
        }
        self.order.push_back(key);
        if self.order.len() > MAX_RECENT_REQUESTS
            && let Some(oldest) = self.order.pop_front()
        {
            self.ids.remove(&oldest);
        }
        true
    }

    /// Atomically replaces the persisted request journal where supported.
    #[cfg(test)]
    fn persist(&self, path: &Path) -> Result<()> {
        persist_order(path, &self.order)
    }
}

/// Appends a suffix to a path without changing its parent directory.
fn suffixed_path(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

/// Records a marker that prevents command delivery while the journal history
/// is unknown.
fn ensure_blocked_marker(path: &Path) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs_err::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create the IPC blocked-delivery marker directory {}",
                parent.display()
            )
        })?;
    }
    let mut options = fs_err::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use fs_err::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
        Err(error) => {
            return Err(anyhow_ext::Error::from(error).context(format!(
                "Failed to create the IPC blocked-delivery marker {}",
                path.display()
            )));
        }
    };
    file.write_all(
        b"Structured IPC command delivery is disabled because the request journal could not be recovered.\n",
    )
    .with_context(|| {
        format!(
            "Failed to write the IPC blocked-delivery marker {}",
            path.display()
        )
    })?;
    file.sync_all().with_context(|| {
        format!(
            "Failed to sync the IPC blocked-delivery marker {}",
            path.display()
        )
    })?;
    sync_parent(path).with_context(|| {
        format!(
            "Failed to sync the IPC blocked-delivery marker directory for {}",
            path.display()
        )
    })
}

/// Moves a damaged journal aside without replacing an existing quarantine.
fn quarantine_invalid_journal(path: &Path) -> Result<PathBuf> {
    let mut suffix = DEDUP_QUARANTINE_SUFFIX.to_owned();
    let mut index = 1;
    let destination = loop {
        let candidate = suffixed_path(path, &suffix);
        if !candidate.exists() {
            break candidate;
        }
        suffix = format!("{DEDUP_QUARANTINE_SUFFIX}.{index}");
        index += 1;
    };
    fs_err::rename(path, &destination).with_context(|| {
        format!(
            "Failed to quarantine the invalid IPC request journal {} as {}",
            path.display(),
            destination.display()
        )
    })?;
    sync_parent(path).with_context(|| {
        format!(
            "Failed to sync the IPC request journal directory after quarantining {}",
            path.display()
        )
    })?;
    Ok(destination)
}

/// Quarantines a damaged journal and leaves a durable marker that blocks
/// command delivery until a user has verified the lost deduplication history.
fn recover_invalid_journal(path: &Path, blocked_path: &Path, reason: &anyhow_ext::Error) -> String {
    let mut diagnostic = format!(
        "The IPC request journal {} is invalid. Command delivery has been disabled to prevent \
         duplicate execution: {reason:#}",
        path.display()
    );
    if let Err(error) = ensure_blocked_marker(blocked_path) {
        diagnostic.push_str(&format!(
            " The blocked-delivery marker {} could not be created, so the invalid journal was \
             left in place: {error:#}",
            blocked_path.display()
        ));
        return diagnostic;
    }
    diagnostic.push_str(&format!(
        " The blocked-delivery marker is {}.",
        blocked_path.display()
    ));
    match quarantine_invalid_journal(path) {
        Ok(destination) => {
            diagnostic.push_str(&format!(
                " The invalid journal was quarantined as {}.",
                destination.display()
            ))
        }
        Err(error) => {
            diagnostic.push_str(&format!(
                " The invalid journal could not be quarantined: {error:#}"
            ))
        }
    }
    diagnostic
}

/// Atomically writes a request-id journal where supported.
fn persist_order(path: &Path, order: &VecDeque<RequestId>) -> Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs_err::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create the IPC request journal directory {}",
                parent.display()
            )
        })?;
    }
    let ids = order.iter().copied().collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&ids).context("Failed to encode the IPC request journal")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent.unwrap_or_else(|| Path::new(".")))
        .context("Failed to create a temporary IPC request journal")?;
    temporary
        .write_all(&bytes)
        .context("Failed to write the temporary IPC request journal")?;
    temporary
        .flush()
        .context("Failed to flush the temporary IPC request journal")?;
    temporary
        .as_file()
        .sync_all()
        .context("Failed to sync the temporary IPC request journal")?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| {
            format!(
                "Failed to replace the IPC request journal {}",
                path.display()
            )
        })?;

    // The file contents are durable before the rename. Sync the directory as
    // well so the replacement name survives a sudden power loss on Unix.
    sync_parent(path).with_context(|| {
        format!(
            "Failed to sync the IPC request journal directory for {}",
            path.display()
        )
    })?;
    Ok(())
}

/// Runs the receive loop for an owned IPC endpoint.
fn listen(
    socket: UdpSocket,
    sender: Sender<IpcMessage>,
    auth: AuthKey,
    owner: u128,
    mut recent: RecentRequests,
    acknowledge: AckBehavior,
) {
    let mut buffer = vec![0; MAX_DATAGRAM_SIZE];
    let mut dropped_first_ack = false;
    loop {
        let (len, source) = match socket.recv_from(&mut buffer) {
            Ok(received) => received,
            Err(error) => {
                log::error!("IPC receive failed: {error}");
                continue;
            }
        };

        let request = serde_json::from_slice::<Request>(&buffer[..len]).ok();
        let Some(request) = request else {
            // Accept the legacy raw-message framing so an older launcher can
            // still deliver a command to a new frontend. Legacy messages have
            // no id or acknowledgement, so they are one-shot compatibility
            // traffic only. We never send them as a fallback from the new
            // sender because that could not guarantee exactly-once delivery.
            let message = match serde_json::from_slice::<IpcMessage>(&buffer[..len]) {
                Ok(message) => message,
                Err(error) => {
                    log::error!("Broken IPC message: {error}");
                    continue;
                }
            };
            log::debug!("Received a legacy 1-click install message");
            log::trace!("{message:?}");
            match sender.try_send(message) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    log::error!("The IPC message queue is full; a legacy IPC message was rejected");
                }
                Err(TrySendError::Disconnected(_)) => break,
            }
            continue;
        };

        match request.verify(&auth) {
            Ok(true) => {}
            Ok(false) => {
                log::warn!("Ignoring an unauthenticated IPC request");
                continue;
            }
            Err(error) => {
                log::error!("Failed to authenticate an IPC request: {error:#}");
                continue;
            }
        }

        if request.wire_version != WIRE_VERSION || request.protocol_version != PROTOCOL_VERSION {
            let outcome = ResponseOutcome::Incompatible {
                supported_wire:     WIRE_VERSION,
                supported_protocol: PROTOCOL_VERSION,
            };
            send_response(
                &socket,
                &auth,
                owner,
                request.id,
                outcome,
                source,
                acknowledge,
                &mut dropped_first_ack,
            );
            continue;
        }

        let payload = match serde_json::from_value::<RequestPayload>(request.payload) {
            Ok(payload) => payload,
            Err(error) => {
                log::warn!("Rejecting an IPC request with an invalid payload: {error}");
                send_response(
                    &socket,
                    &auth,
                    owner,
                    request.id,
                    ResponseOutcome::Rejected,
                    source,
                    acknowledge,
                    &mut dropped_first_ack,
                );
                continue;
            }
        };

        let outcome = match payload {
            RequestPayload::Probe => ResponseOutcome::Accepted,
            RequestPayload::Deliver { message } => {
                if recent.blocked {
                    log::warn!(
                        "Rejecting a structured IPC command because the request journal could not \
                         be recovered; delivery is blocked to prevent duplicate execution"
                    );
                    ResponseOutcome::Rejected
                } else if recent.contains(request.id) {
                    // This is a retry of a request already accepted by the
                    // receiver. It must not be queued a second time.
                    ResponseOutcome::Accepted
                } else if sender.is_full() {
                    log::warn!("Rejecting an IPC request because the message queue is full");
                    ResponseOutcome::Rejected
                } else if sender.is_disconnected() {
                    break;
                } else {
                    log::debug!("Received 1-click install message");
                    log::trace!("{message:?}");

                    // Persist the id before delivering the command. If the
                    // journal cannot be written, reject without delivering:
                    // claiming durable acceptance would be false, while
                    // delivering first could permit a duplicate after a
                    // restart.
                    match recent.insert(request.id) {
                        Ok(true) => {
                            match sender.send(message) {
                                Ok(()) => ResponseOutcome::Accepted,
                                Err(_) => break,
                            }
                        }
                        Ok(false) => ResponseOutcome::Accepted,
                        Err(error) => {
                            log::error!(
                                "Failed to persist the IPC request journal; rejecting the request \
                                 before delivery because durable acceptance was not established: \
                                 {error:#}"
                            );
                            ResponseOutcome::Rejected
                        }
                    }
                }
            }
        };
        send_response(
            &socket,
            &auth,
            owner,
            request.id,
            outcome,
            source,
            acknowledge,
            &mut dropped_first_ack,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn send_response(
    socket: &UdpSocket,
    auth: &AuthKey,
    owner: u128,
    id: RequestId,
    outcome: ResponseOutcome,
    source: SocketAddr,
    acknowledge: AckBehavior,
    dropped_first_ack: &mut bool,
) {
    if acknowledge == AckBehavior::Never {
        return;
    }
    if acknowledge == AckBehavior::DropFirst && !*dropped_first_ack {
        *dropped_first_ack = true;
        return;
    }

    let response = match Response::new(auth, owner, id, outcome) {
        Ok(response) => response,
        Err(error) => {
            log::error!("Failed to build an IPC response: {error:#}");
            return;
        }
    };
    let bytes = match serde_json::to_vec(&response) {
        Ok(bytes) => bytes,
        Err(error) => {
            log::error!("Failed to encode IPC response: {error}");
            return;
        }
    };
    if let Err(error) = socket.send_to(&bytes, source) {
        log::error!("Failed to acknowledge IPC message: {error}");
    }
}

/// Sends a request and waits for the receiver's explicit acknowledgement.
///
/// The same request id and proof are retransmitted until it is acknowledged.
/// Receivers authenticate and deduplicate that id, so a lost request or
/// acknowledgement cannot execute the command twice.
fn send_request(
    address: SocketAddr,
    payload: RequestPayload,
    timeout: Duration,
    auth: &AuthKey,
) -> std::result::Result<(), RequestFailure> {
    let request = Request::new(auth, payload).map_err(RequestFailure::not_sent)?;
    let bytes = serde_json::to_vec(&request)
        .map_err(|error| RequestFailure::not_sent(anyhow_ext::anyhow!(error)))?;

    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|error| RequestFailure::not_sent(anyhow_ext::anyhow!(error)))?;
    socket
        .connect(address)
        .map_err(|error| RequestFailure::not_sent(anyhow_ext::anyhow!(error)))?;

    let deadline = Instant::now() + timeout;
    let mut sent = false;
    loop {
        if let Err(error) = socket.send(&bytes) {
            let error = anyhow_ext::anyhow!(error);
            return Err(if sent {
                RequestFailure::ambiguous(error)
            } else {
                RequestFailure::not_sent(error)
            });
        }
        sent = true;

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(RequestFailure::ambiguous(anyhow_ext::anyhow!(
                "The IPC receiver did not send an authenticated acknowledgement"
            )));
        }
        socket
            .set_read_timeout(Some(remaining.min(ACK_RETRY_INTERVAL)))
            .map_err(|error| RequestFailure::ambiguous(anyhow_ext::anyhow!(error)))?;
        let mut buffer = vec![0; MAX_DATAGRAM_SIZE];
        match socket.recv(&mut buffer) {
            Ok(len) => {
                let response = match serde_json::from_slice::<Response>(&buffer[..len]) {
                    Ok(response) => response,
                    Err(error) => {
                        log::warn!("Invalid IPC response: {error}");
                        continue;
                    }
                };
                if response.id != request.id {
                    log::warn!("Ignoring an IPC response for a different request");
                    continue;
                }
                match response.verify(auth) {
                    Ok(true) => {}
                    Ok(false) => {
                        log::warn!("Ignoring an unauthenticated IPC response");
                        continue;
                    }
                    Err(error) => {
                        log::warn!("Failed to authenticate an IPC response: {error:#}");
                        continue;
                    }
                }

                // The response envelope carries the versions supported by the
                // endpoint. Handle an explicit incompatibility before
                // comparing those versions, otherwise the diagnostic response
                // itself would be discarded as a mismatch.
                let endpoint_wire = response.wire_version;
                let endpoint_protocol = response.protocol_version;
                if let ResponseOutcome::Incompatible {
                    supported_wire,
                    supported_protocol,
                } = &response.outcome
                {
                    log::trace!(
                        "IPC peer reported incompatible versions (wire {supported_wire}, protocol \
                         {supported_protocol})"
                    );
                    return Err(RequestFailure::rejected(anyhow_ext::anyhow!(
                        "The IPC endpoint uses an incompatible protocol (endpoint wire version \
                         {endpoint_wire}, endpoint protocol version {endpoint_protocol}; this \
                         build supports wire version {WIRE_VERSION}, protocol version \
                         {PROTOCOL_VERSION})"
                    )));
                }
                if endpoint_wire != WIRE_VERSION || endpoint_protocol != PROTOCOL_VERSION {
                    return Err(RequestFailure::rejected(anyhow_ext::anyhow!(
                        "The IPC endpoint uses an incompatible protocol (endpoint wire version \
                         {endpoint_wire}, endpoint protocol version {endpoint_protocol}; this \
                         build supports wire version {WIRE_VERSION}, protocol version \
                         {PROTOCOL_VERSION})"
                    )));
                }

                match response.outcome {
                    ResponseOutcome::Accepted => return Ok(()),
                    ResponseOutcome::Incompatible { .. } => {
                        return Err(RequestFailure::rejected(anyhow_ext::anyhow!(
                            "The IPC endpoint uses an incompatible protocol (endpoint wire \
                             version {endpoint_wire}, endpoint protocol version \
                             {endpoint_protocol}; this build supports wire version \
                             {WIRE_VERSION}, protocol version {PROTOCOL_VERSION})"
                        )));
                    }
                    ResponseOutcome::Rejected => {
                        return Err(RequestFailure::rejected(anyhow_ext::anyhow!(
                            "The IPC endpoint rejected the request"
                        )));
                    }
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(error) => {
                return Err(RequestFailure::ambiguous(anyhow_ext::anyhow!(error)));
            }
        }
    }
}

/// Forwards a command-line request to an existing frontend instance.
fn forward(
    address: SocketAddr,
    message: IpcMessage,
    timeout: Duration,
    auth: &AuthKey,
) -> std::result::Result<(), RequestFailure> {
    send_request(address, RequestPayload::Deliver { message }, timeout, auth)
}

/// Checks whether a compatible frontend instance owns the interface.
fn probe(
    address: SocketAddr,
    timeout: Duration,
    auth: &AuthKey,
) -> std::result::Result<(), RequestFailure> {
    send_request(address, RequestPayload::Probe, timeout, auth)
}

/// Prepares the IPC endpoint and handles any command-line request.
pub fn prepare(address: SocketAddr, initial: Option<IpcMessage>) -> Result<Prepared> {
    prepare_with_mode(
        address,
        initial,
        ACK_TIMEOUT,
        BIND_RETRY_TIMEOUT,
        &load_or_create_auth_key(&default_auth_key_path())
            .context("Failed to prepare the local IPC capability")?,
        Some(default_dedup_path()),
        StartupMode::Normal,
    )
}

/// Prepares the IPC endpoint without forwarding the request elsewhere.
///
/// A launch that carries a mode override cannot hand its request to an
/// already-running instance, because that instance cannot honor the
/// override. This variant therefore never forwards: it either becomes the
/// owner (delivering the request locally) or reports that an owner exists.
pub fn prepare_local_only(address: SocketAddr, initial: Option<IpcMessage>) -> Result<Prepared> {
    prepare_with_mode(
        address,
        initial,
        ACK_TIMEOUT,
        BIND_RETRY_TIMEOUT,
        &load_or_create_auth_key(&default_auth_key_path())
            .context("Failed to prepare the local IPC capability")?,
        Some(default_dedup_path()),
        StartupMode::LocalOnly,
    )
}

/// Prepares the IPC endpoint for a restart replacement.
///
/// A replacement must wait for the previous owner to release the endpoint.
/// Treating that owner as an ordinary long-lived instance would make the
/// replacement exit before opening its frontend.
pub fn prepare_replacement(address: SocketAddr, initial: Option<IpcMessage>) -> Result<Prepared> {
    prepare_with_mode(
        address,
        initial,
        ACK_TIMEOUT,
        REPLACEMENT_BIND_RETRY_TIMEOUT,
        &load_or_create_auth_key(&default_auth_key_path())
            .context("Failed to prepare the local IPC capability")?,
        Some(default_dedup_path()),
        StartupMode::Replacement,
    )
}

#[cfg(test)]
fn prepare_with_timeouts(
    address: SocketAddr,
    initial: Option<IpcMessage>,
    ack_timeout: Duration,
    bind_retry_timeout: Duration,
) -> Result<Prepared> {
    let auth = AuthKey::random()?;
    prepare_with_mode(
        address,
        initial,
        ack_timeout,
        bind_retry_timeout,
        &auth,
        None,
        StartupMode::Normal,
    )
}

#[cfg(test)]
fn prepare_replacement_with_timeouts(
    address: SocketAddr,
    initial: Option<IpcMessage>,
    ack_timeout: Duration,
    bind_retry_timeout: Duration,
) -> Result<Prepared> {
    let auth = AuthKey::random()?;
    prepare_with_mode(
        address,
        initial,
        ack_timeout,
        bind_retry_timeout,
        &auth,
        None,
        StartupMode::Replacement,
    )
}

#[cfg(test)]
fn prepare_with_auth(
    address: SocketAddr,
    initial: Option<IpcMessage>,
    ack_timeout: Duration,
    bind_retry_timeout: Duration,
    auth: &AuthKey,
) -> Result<Prepared> {
    prepare_with_mode(
        address,
        initial,
        ack_timeout,
        bind_retry_timeout,
        auth,
        None,
        StartupMode::Normal,
    )
}

#[cfg(test)]
fn prepare_with_auth_and_journal(
    address: SocketAddr,
    initial: Option<IpcMessage>,
    ack_timeout: Duration,
    bind_retry_timeout: Duration,
    auth: &AuthKey,
    journal: PathBuf,
) -> Result<Prepared> {
    prepare_with_mode(
        address,
        initial,
        ack_timeout,
        bind_retry_timeout,
        auth,
        Some(journal),
        StartupMode::Normal,
    )
}

fn prepare_with_mode(
    address: SocketAddr,
    initial: Option<IpcMessage>,
    ack_timeout: Duration,
    bind_retry_timeout: Duration,
    auth: &AuthKey,
    dedup_path: Option<PathBuf>,
    mode: StartupMode,
) -> Result<Prepared> {
    let mut initial = initial;
    let first_bind_error =
        match Listener::bind_with_dedup(address, auth.clone(), dedup_path.clone()) {
            Ok(listener) => return listener.spawn_local(initial),
            Err(error) => error,
        };
    let bind_diagnostic =
        format!("Could not bind the local IPC endpoint at {address}: {first_bind_error:#}");
    log::warn!("{bind_diagnostic}");

    // An ordinary launch may forward its command to an existing owner. A
    // replacement must not do that: the predecessor is about to exit, and
    // forwarding would make the replacement exit as well. A replacement waits
    // for ownership and then delivers its initial command locally. A launch
    // that cannot be forwarded (a mode override) waits for ownership too, and
    // reports the conflict instead of handing the request to an instance that
    // would ignore it.
    if mode == StartupMode::Normal
        && let Some(message) = initial.take()
    {
        match forward(address, message, ack_timeout, auth) {
            Ok(()) => return Ok(Prepared::Forwarded),
            Err(failure) => {
                // Once a datagram may have reached the receiver, processing it
                // locally as a fallback could execute it twice. Report the
                // conflict instead of opening a duplicate frontend.
                let detail = match failure.kind {
                    RequestFailureKind::NotSent => {
                        "The request was not sent. No duplicate frontend was opened."
                    }
                    RequestFailureKind::Rejected => {
                        "The endpoint definitively rejected the request. No duplicate frontend was \
                         opened."
                    }
                    RequestFailureKind::Ambiguous => {
                        "The request may have been delivered, but no authenticated acknowledgement \
                         was received. The endpoint may be an older or incompatible UKMM instance, \
                         or an unrelated local process. No duplicate frontend was opened."
                    }
                };
                return Ok(Prepared::Unavailable(format!(
                    "{bind_diagnostic}; could not deliver the command-line request: {:#}. {detail}",
                    failure.error
                )));
            }
        }
    }

    // A launch without a command must detect a live compatible owner
    // immediately. Waiting for the full bind-retry window before probing makes
    // a second launch appear hung even though the request was merely to open
    // the existing frontend. If the probe is inconclusive, the bind loop
    // below still handles an owner that is in the process of exiting.
    //
    // A launch that may not forward its request probes for the same reason:
    // it has to learn that an owner exists before it can report the
    // conflict, and it must not wait out the whole bind-retry window first.
    if mode != StartupMode::Replacement
        && (initial.is_none() || mode == StartupMode::LocalOnly)
        && let Ok(()) = probe(address, ack_timeout, auth)
    {
        return Ok(Prepared::Existing);
    }

    let deadline = Instant::now() + bind_retry_timeout;
    loop {
        match Listener::bind_with_dedup(address, auth.clone(), dedup_path.clone()) {
            Ok(listener) => return listener.spawn_local(initial),
            Err(_) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                thread::sleep(remaining.min(BIND_RETRY_INTERVAL));
            }
        }
    }

    if mode == StartupMode::Replacement {
        return Ok(Prepared::Unavailable(format!(
            "{bind_diagnostic}; the restart replacement waited for the previous owner to release \
             the endpoint, but the endpoint remained occupied"
        )));
    }

    match probe(address, ack_timeout, auth) {
        Ok(()) => Ok(Prepared::Existing),
        Err(failure) => {
            // The predecessor may have exited while the compatibility probe was
            // in flight. Make one final bind attempt before reporting a
            // conflict so a restart replacement can still take ownership.
            match Listener::bind_with_dedup(address, auth.clone(), dedup_path) {
                Ok(listener) => listener.spawn_local(initial),
                Err(error) => {
                    let last_bind_error = format!("{error:#}");
                    let detail = match failure.kind {
                        RequestFailureKind::NotSent => "The compatibility request was not sent.",
                        RequestFailureKind::Rejected => {
                            "The endpoint definitively rejected the compatibility request."
                        }
                        RequestFailureKind::Ambiguous => {
                            "The endpoint did not send an authenticated compatibility response. It \
                             may be an older or incompatible UKMM instance, or an unrelated local \
                             process."
                        }
                    };
                    Ok(Prepared::Unavailable(format!(
                        "{bind_diagnostic}; final bind error: {last_bind_error}; {detail} ({:#})",
                        failure.error
                    )))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unused_address() -> SocketAddr {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind an unused address");
        socket.local_addr().expect("read the unused address")
    }

    fn test_auth() -> AuthKey {
        AuthKey([0x5a; AUTH_KEY_LENGTH])
    }

    fn exchange_request(address: SocketAddr, request: &Request) -> Response {
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind the sender");
        sender
            .send_to(
                &serde_json::to_vec(request).expect("encode the request"),
                address,
            )
            .expect("send the request");
        sender
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("set the response timeout");
        let mut buffer = vec![0; MAX_DATAGRAM_SIZE];
        let len = sender.recv(&mut buffer).expect("receive the response");
        serde_json::from_slice::<Response>(&buffer[..len]).expect("decode the response")
    }

    #[test]
    fn a_first_instance_queues_the_command_line_message_locally() {
        let address = unused_address();
        let auth = test_auth();
        let Prepared::Local {
            messages: receiver, ..
        } = prepare_with_auth(
            address,
            Some(IpcMessage::OneClick("https://example.test/mod".into())),
            Duration::from_millis(100),
            Duration::ZERO,
            &auth,
        )
        .expect("prepare the first instance")
        else {
            panic!("the first instance must own the interface");
        };

        let message = receiver.recv().expect("receive the local message");
        assert!(matches!(message, IpcMessage::OneClick(url) if url == "https://example.test/mod"));
    }

    #[test]
    fn an_existing_instance_acknowledges_forwarded_messages() {
        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind(address, auth.clone()).expect("bind the existing instance");
        let receiver = listener
            .spawn(Some(IpcMessage::OneClick("local".into())))
            .expect("spawn the existing instance");
        assert!(matches!(
            receiver.recv().expect("receive the local message"),
            IpcMessage::OneClick(_)
        ));

        let Prepared::Forwarded = prepare_with_auth(
            address,
            Some(IpcMessage::OneClick("forwarded".into())),
            Duration::from_millis(100),
            Duration::ZERO,
            &auth,
        )
        .expect("forward to the existing instance") else {
            panic!("the request must be forwarded");
        };

        let message = receiver.recv().expect("receive the forwarded message");
        assert!(matches!(message, IpcMessage::OneClick(url) if url == "forwarded"));
    }

    #[test]
    fn an_existing_compatible_owner_is_detected_without_opening_a_frontend() {
        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind(address, auth.clone()).expect("bind the existing instance");
        let _receiver = listener.spawn(None).expect("spawn the existing instance");

        let started = Instant::now();
        let prepared = prepare_with_auth(
            address,
            None,
            Duration::from_millis(500),
            Duration::from_secs(2),
            &auth,
        )
        .expect("probe the existing instance");
        assert!(matches!(prepared, Prepared::Existing));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "an existing owner was not detected before the bind-retry deadline"
        );
    }

    #[test]
    fn a_local_only_launch_reports_an_owner_without_forwarding_its_request() {
        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind(address, auth.clone()).expect("bind the existing instance");
        let receiver = listener.spawn(None).expect("spawn the existing instance");

        let prepared = prepare_with_mode(
            address,
            Some(IpcMessage::OneClick("must-not-forward".into())),
            Duration::from_millis(100),
            Duration::ZERO,
            &auth,
            None,
            StartupMode::LocalOnly,
        )
        .expect("probe the existing instance");

        assert!(matches!(prepared, Prepared::Existing));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn a_missing_receiver_is_not_detected_by_udp_connect() {
        let address = unused_address();
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind a sender socket");
        socket.connect(address).expect("UDP connect must succeed");
        socket
            .send(b"probe")
            .expect("UDP send must succeed without a receiver");
        socket
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("set the timeout");
        let mut buffer = [0; 5];
        assert!(socket.recv(&mut buffer).is_err());
    }

    #[test]
    fn an_ambiguous_forward_is_not_executed_locally() {
        let address = unused_address();
        let _occupied = UdpSocket::bind(address).expect("occupy the interface");

        let Prepared::Unavailable(message) = prepare_with_timeouts(
            address,
            Some(IpcMessage::OneClick("must-not-run-twice".into())),
            Duration::from_millis(50),
            Duration::ZERO,
        )
        .expect("report the ambiguous request") else {
            panic!("an ambiguous request must not open a local fallback");
        };
        assert!(message.contains("Could not bind"));
        assert!(message.contains("No duplicate frontend was opened"));
    }

    #[test]
    fn a_lost_acknowledgement_does_not_execute_the_request_twice() {
        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind(address, auth.clone()).expect("bind the receiver");
        let receiver = listener
            .spawn_with_ack(None, AckBehavior::DropFirst)
            .expect("spawn the receiver");

        let Prepared::Forwarded = prepare_with_auth(
            address,
            Some(IpcMessage::OneClick("exactly-once".into())),
            Duration::from_millis(500),
            Duration::ZERO,
            &auth,
        )
        .expect("retry after the lost acknowledgement") else {
            panic!("the retry must be acknowledged");
        };

        let message = receiver.recv().expect("receive the accepted request");
        assert!(matches!(message, IpcMessage::OneClick(url) if url == "exactly-once"));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn a_request_id_is_deduplicated_across_endpoint_owners() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let journal = directory.path().join(DEDUP_FILE);
        let auth = test_auth();
        let first_address = unused_address();
        let second_address = unused_address();
        let first = Listener::bind_with_dedup(first_address, auth.clone(), Some(journal.clone()))
            .expect("bind the first owner");
        let first_receiver = first.spawn(None).expect("spawn the first owner");

        let request = Request::new(&auth, RequestPayload::Deliver {
            message: IpcMessage::OneClick("exactly-once".into()),
        })
        .expect("build the request");
        let bytes = serde_json::to_vec(&request).expect("encode the request");
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind the sender");
        sender
            .send_to(&bytes, first_address)
            .expect("send the request to the first owner");
        assert!(matches!(
            first_receiver.recv_timeout(Duration::from_secs(1)),
            Ok(IpcMessage::OneClick(url)) if url == "exactly-once"
        ));

        sender
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("set the response timeout");
        let mut buffer = vec![0; MAX_DATAGRAM_SIZE];
        let len = sender
            .recv(&mut buffer)
            .expect("receive the first acknowledgement");
        let response =
            serde_json::from_slice::<Response>(&buffer[..len]).expect("decode the acknowledgement");
        assert!(matches!(response.outcome, ResponseOutcome::Accepted));

        let second = Listener::bind_with_dedup(second_address, auth, Some(journal))
            .expect("bind the replacement owner");
        let second_receiver = second.spawn(None).expect("spawn the replacement owner");
        sender
            .send_to(&bytes, second_address)
            .expect("retry the request against the replacement owner");
        let len = sender
            .recv(&mut buffer)
            .expect("receive the replacement acknowledgement");
        let response =
            serde_json::from_slice::<Response>(&buffer[..len]).expect("decode the acknowledgement");
        assert!(matches!(response.outcome, ResponseOutcome::Accepted));
        assert!(
            second_receiver.try_recv().is_err(),
            "the replacement owner executed a request already accepted by its predecessor"
        );
    }

    #[test]
    fn a_journal_persistence_failure_rejects_before_delivery() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let journal = directory.path().join("dedup");

        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind_with_dedup(address, auth.clone(), Some(journal.clone()))
            .expect("bind the listener");
        let receiver = listener.spawn(None).expect("spawn the listener");
        // Make the destination unreplaceable after the listener has loaded its
        // journal. The atomic writer must reject the request before delivery.
        fs_err::create_dir(&journal).expect("block the journal destination");
        let request = Request::new(&auth, RequestPayload::Deliver {
            message: IpcMessage::OneClick("must-not-run".into()),
        })
        .expect("build the request");

        let response = exchange_request(address, &request);
        assert!(matches!(response.outcome, ResponseOutcome::Rejected));
        assert!(
            receiver.try_recv().is_err(),
            "a request whose journal could not be persisted must not be delivered"
        );

        // The failed reservation was not retained in memory or on disk, so a
        // retry can succeed once the filesystem problem is fixed.
        fs_err::remove_dir(&journal).expect("unblock the journal destination");
        let response = exchange_request(address, &request);
        assert!(matches!(response.outcome, ResponseOutcome::Accepted));
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(1)),
            Ok(IpcMessage::OneClick(url)) if url == "must-not-run"
        ));
    }

    #[test]
    fn a_blocked_delivery_marker_prevents_command_delivery() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let journal = directory.path().join(DEDUP_FILE);
        let blocked = suffixed_path(&journal, DEDUP_BLOCKED_SUFFIX);
        fs_err::write(&journal, b"[]").expect("write an empty request journal");
        ensure_blocked_marker(&blocked).expect("create the blocked-delivery marker");

        let address = unused_address();
        let auth = test_auth();
        let Prepared::Local {
            messages: receiver,
            warning,
        } = prepare_with_auth_and_journal(
            address,
            None,
            Duration::from_millis(100),
            Duration::ZERO,
            &auth,
            journal,
        )
        .expect("start with the blocked-delivery marker")
        else {
            panic!("the frontend must start with delivery blocked");
        };
        assert!(
            warning
                .as_deref()
                .is_some_and(|warning| warning.contains("blocked-delivery marker"))
        );

        let probe = Request::new(&auth, RequestPayload::Probe).expect("build the probe");
        let response = exchange_request(address, &probe);
        assert!(matches!(response.outcome, ResponseOutcome::Accepted));

        let delivery = Request::new(&auth, RequestPayload::Deliver {
            message: IpcMessage::OneClick("must-not-run".into()),
        })
        .expect("build the delivery");
        let response = exchange_request(address, &delivery);
        assert!(matches!(response.outcome, ResponseOutcome::Rejected));
        assert!(
            receiver.try_recv().is_err(),
            "a command ran while the blocked-delivery marker was present"
        );
    }

    #[test]
    fn a_replacement_reloads_the_journal_after_acquiring_the_endpoint() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let journal = directory.path().join(DEDUP_FILE);
        let address = unused_address();
        let auth = test_auth();
        let request = Request::new(&auth, RequestPayload::Deliver {
            message: IpcMessage::OneClick("accepted-by-predecessor".into()),
        })
        .expect("build the request");

        let predecessor = UdpSocket::bind(address).expect("occupy the predecessor endpoint");
        let (started_tx, started_rx) = flume::bounded(1);
        let replacement = thread::spawn({
            let auth = auth.clone();
            let journal = journal.clone();
            move || {
                started_tx.send(()).expect("signal replacement startup");
                prepare_with_mode(
                    address,
                    None,
                    Duration::from_millis(50),
                    Duration::from_secs(2),
                    &auth,
                    Some(journal),
                    StartupMode::Replacement,
                )
            }
        });
        started_rx.recv().expect("wait for replacement startup");
        thread::sleep(Duration::from_millis(200));

        // Simulate the predecessor accepting and persisting the request after
        // the replacement started waiting but before it acquired ownership.
        let mut recent = RecentRequests::default();
        assert!(recent.insert_in_memory(request.id));
        recent
            .persist(&journal)
            .expect("persist the predecessor journal");

        drop(predecessor);
        let Prepared::Local {
            messages: receiver, ..
        } = replacement
            .join()
            .expect("join the replacement")
            .expect("acquire the predecessor endpoint")
        else {
            panic!("the replacement must acquire the endpoint");
        };

        let response = exchange_request(address, &request);
        assert!(matches!(response.outcome, ResponseOutcome::Accepted));
        assert!(
            receiver.try_recv().is_err(),
            "the replacement used a stale journal snapshot and executed the request twice"
        );
    }

    #[test]
    fn a_corrupt_journal_is_quarantined_without_blocking_ordinary_startup() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let journal = directory.path().join(DEDUP_FILE);
        fs_err::write(&journal, b"not a request journal").expect("write the corrupt journal");

        let address = unused_address();
        let auth = test_auth();
        let Prepared::Local {
            messages: receiver,
            warning,
        } = prepare_with_auth_and_journal(
            address,
            None,
            Duration::from_millis(100),
            Duration::ZERO,
            &auth,
            journal.clone(),
        )
        .expect("start despite the corrupt journal")
        else {
            panic!("the frontend must start despite the corrupt journal");
        };
        assert!(
            warning
                .as_deref()
                .is_some_and(|warning| warning.contains("duplicate execution"))
        );
        assert!(!journal.exists());
        assert!(suffixed_path(&journal, DEDUP_QUARANTINE_SUFFIX).exists());
        assert!(suffixed_path(&journal, DEDUP_BLOCKED_SUFFIX).exists());

        let probe = Request::new(&auth, RequestPayload::Probe).expect("build the probe");
        let response = exchange_request(address, &probe);
        assert!(matches!(response.outcome, ResponseOutcome::Accepted));

        let delivery = Request::new(&auth, RequestPayload::Deliver {
            message: IpcMessage::OneClick("must-not-run".into()),
        })
        .expect("build the delivery");
        let response = exchange_request(address, &delivery);
        assert!(matches!(response.outcome, ResponseOutcome::Rejected));
        assert!(
            receiver.try_recv().is_err(),
            "a command must not run while the deduplication history is unknown"
        );
    }

    #[test]
    fn a_replacement_keeps_its_initial_message_for_local_delivery() {
        let address = unused_address();
        let predecessor = UdpSocket::bind(address).expect("bind the predecessor endpoint");
        let reader = predecessor
            .try_clone()
            .expect("clone the predecessor endpoint");
        let observer = thread::spawn(move || {
            reader
                .set_read_timeout(Some(Duration::from_millis(300)))
                .expect("set the observer timeout");
            let mut buffer = vec![0; MAX_DATAGRAM_SIZE];
            reader.recv_from(&mut buffer).is_ok()
        });
        drop(predecessor);

        let Prepared::Local {
            messages: receiver, ..
        } = prepare_replacement_with_timeouts(
            address,
            Some(IpcMessage::OneClick("replacement-local".into())),
            Duration::from_millis(50),
            Duration::from_secs(2),
        )
        .expect("wait for the predecessor to exit")
        else {
            panic!("the replacement must wait for and then own the endpoint");
        };
        assert!(
            !observer.join().expect("join the predecessor observer"),
            "the replacement forwarded its initial message to the predecessor"
        );
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(1)),
            Ok(IpcMessage::OneClick(url)) if url == "replacement-local"
        ));
    }

    #[test]
    fn a_restart_replacement_waits_instead_of_reporting_the_previous_owner_as_existing() {
        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind(address, auth).expect("bind the previous owner");
        let _receiver = listener.spawn(None).expect("spawn the previous owner");

        let prepared = prepare_replacement_with_timeouts(
            address,
            None,
            Duration::from_millis(50),
            Duration::ZERO,
        )
        .expect("report the occupied replacement endpoint");
        assert!(matches!(prepared, Prepared::Unavailable(_)));
    }

    #[test]
    fn a_restart_replacement_claims_the_endpoint_after_the_previous_owner_exits() {
        let address = unused_address();
        let previous_owner = UdpSocket::bind(address).expect("bind the previous owner");
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(previous_owner);
        });

        let Prepared::Local {
            messages: receiver, ..
        } = prepare_replacement_with_timeouts(
            address,
            None,
            Duration::from_millis(50),
            Duration::from_secs(1),
        )
        .expect("claim the released interface")
        else {
            panic!("the replacement must own the interface");
        };
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn a_request_without_any_acknowledgement_is_never_run_locally() {
        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind(address, auth.clone()).expect("bind the receiver");
        let receiver = listener
            .spawn_with_ack(None, AckBehavior::Never)
            .expect("spawn the receiver");

        let Prepared::Unavailable(_) = prepare_with_auth(
            address,
            Some(IpcMessage::OneClick("exactly-once".into())),
            Duration::from_millis(100),
            Duration::ZERO,
            &auth,
        )
        .expect("report the missing acknowledgement") else {
            panic!("a missing acknowledgement must not open a local fallback");
        };

        let message = receiver.recv().expect("receive the accepted request");
        assert!(matches!(message, IpcMessage::OneClick(url) if url == "exactly-once"));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn a_replacement_can_claim_the_interface_after_the_previous_owner_exits() {
        let address = unused_address();
        let auth = test_auth();
        let previous_owner = UdpSocket::bind(address).expect("bind the previous owner");
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(previous_owner);
        });

        let Prepared::Local {
            messages: receiver, ..
        } = prepare_with_auth(
            address,
            None,
            Duration::from_millis(50),
            Duration::from_secs(1),
            &auth,
        )
        .expect("claim the released interface")
        else {
            panic!("the replacement must own the interface");
        };
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn an_owner_that_does_not_exit_never_produces_a_listener_less_local_state() {
        let address = unused_address();
        let _occupied = UdpSocket::bind(address).expect("occupy the interface");

        let prepared =
            prepare_with_timeouts(address, None, Duration::from_millis(50), Duration::ZERO)
                .expect("report the occupied interface");
        let Prepared::Unavailable(message) = prepared else {
            panic!("an occupied interface must not produce a local frontend");
        };
        assert!(message.contains(&address.to_string()));
        assert!(message.contains("Could not bind"));
    }

    #[test]
    fn the_new_listener_accepts_the_legacy_raw_message_framing() {
        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind(address, auth).expect("bind the listener");
        let receiver = listener.spawn(None).expect("spawn the listener");

        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind the sender");
        sender
            .send_to(
                &serde_json::to_vec(&IpcMessage::OneClick("legacy".into()))
                    .expect("encode the legacy message"),
                address,
            )
            .expect("send the legacy message");

        let message = receiver.recv().expect("receive the legacy message");
        assert!(matches!(message, IpcMessage::OneClick(url) if url == "legacy"));
    }

    #[test]
    fn a_new_request_is_not_accepted_as_a_legacy_message() {
        let request = Request::new(&test_auth(), RequestPayload::Probe).expect("build a request");
        let bytes = serde_json::to_vec(&request).expect("encode the request");
        assert!(serde_json::from_slice::<IpcMessage>(&bytes).is_err());
    }

    #[test]
    fn a_sender_handles_a_version_mismatch_response_before_discarding_it() {
        let address = unused_address();
        let auth = test_auth();
        let endpoint_wire = WIRE_VERSION + 1;
        let endpoint_protocol = PROTOCOL_VERSION + 2;
        let endpoint = UdpSocket::bind(address).expect("bind the incompatible endpoint");
        let endpoint_thread = thread::spawn({
            let auth = auth.clone();
            move || {
                let mut buffer = vec![0; MAX_DATAGRAM_SIZE];
                let (len, source) = endpoint
                    .recv_from(&mut buffer)
                    .expect("receive the request");
                let request =
                    serde_json::from_slice::<Request>(&buffer[..len]).expect("decode the request");
                let outcome = ResponseOutcome::Incompatible {
                    supported_wire:     endpoint_wire,
                    supported_protocol: endpoint_protocol,
                };
                let mut response = Response {
                    wire_version: endpoint_wire,
                    protocol_version: endpoint_protocol,
                    owner: 1,
                    id: request.id,
                    outcome,
                    proof: [0; AUTH_TAG_LENGTH],
                };
                let body = ResponseBody {
                    wire_version: response.wire_version,
                    protocol_version: response.protocol_version,
                    owner: response.owner,
                    id: response.id,
                    outcome: &response.outcome,
                };
                let body = serde_json::to_vec(&body).expect("encode the response body");
                response.proof = auth.proof(RESPONSE_PROOF_DOMAIN, &body);
                endpoint
                    .send_to(
                        &serde_json::to_vec(&response).expect("encode the response"),
                        source,
                    )
                    .expect("send the mismatch response");
            }
        });

        let failure = send_request(
            address,
            RequestPayload::Probe,
            Duration::from_millis(500),
            &auth,
        )
        .expect_err("the incompatible response must fail the request");
        endpoint_thread
            .join()
            .expect("join the incompatible endpoint");

        assert_eq!(failure.kind, RequestFailureKind::Rejected);
        let diagnostic = format!("{:#}", failure.error);
        assert!(diagnostic.contains(&format!("endpoint wire version {endpoint_wire}")));
        assert!(diagnostic.contains(&format!("endpoint protocol version {endpoint_protocol}")));
        assert!(!diagnostic.contains("requested wire version"));
    }

    #[test]
    fn request_failures_distinguish_not_sent_rejected_and_ambiguous() {
        let auth = test_auth();
        let ipv6 = SocketAddr::V6(std::net::SocketAddrV6::new(
            std::net::Ipv6Addr::LOCALHOST,
            6666,
            0,
            0,
        ));
        let failure = send_request(
            ipv6,
            RequestPayload::Probe,
            Duration::from_millis(50),
            &auth,
        )
        .expect_err("an IPv6 endpoint must fail before the IPv4 request is sent");
        assert_eq!(failure.kind, RequestFailureKind::NotSent);

        let address = unused_address();
        let endpoint = UdpSocket::bind(address).expect("bind the rejecting endpoint");
        let endpoint_thread = thread::spawn({
            let auth = auth.clone();
            move || {
                let mut buffer = vec![0; MAX_DATAGRAM_SIZE];
                let (len, source) = endpoint
                    .recv_from(&mut buffer)
                    .expect("receive the request");
                let request =
                    serde_json::from_slice::<Request>(&buffer[..len]).expect("decode the request");
                let response = Response::new(&auth, 1, request.id, ResponseOutcome::Rejected)
                    .expect("build the rejection");
                endpoint
                    .send_to(
                        &serde_json::to_vec(&response).expect("encode the rejection"),
                        source,
                    )
                    .expect("send the rejection");
            }
        });
        let failure = send_request(
            address,
            RequestPayload::Probe,
            Duration::from_millis(500),
            &auth,
        )
        .expect_err("the endpoint must reject the request");
        endpoint_thread.join().expect("join the rejecting endpoint");
        assert_eq!(failure.kind, RequestFailureKind::Rejected);

        let address = unused_address();
        let _occupied = UdpSocket::bind(address).expect("occupy the silent endpoint");
        let failure = send_request(
            address,
            RequestPayload::Probe,
            Duration::from_millis(50),
            &auth,
        )
        .expect_err("the silent endpoint must produce an ambiguous failure");
        assert_eq!(failure.kind, RequestFailureKind::Ambiguous);
    }

    #[test]
    fn an_incompatible_protocol_version_is_rejected_explicitly() {
        let address = unused_address();
        let auth = test_auth();
        let listener = Listener::bind(address, auth.clone()).expect("bind the listener");
        let _receiver = listener.spawn(None).expect("spawn the listener");

        let mut request = Request::new(&auth, RequestPayload::Probe).expect("build a request");
        request.protocol_version = PROTOCOL_VERSION + 1;
        let body = RequestBody {
            wire_version: request.wire_version,
            protocol_version: request.protocol_version,
            id: request.id,
            payload: &request.payload,
        };
        let body = serde_json::to_vec(&body).expect("encode the request body");
        request.proof = auth.proof(REQUEST_PROOF_DOMAIN, &body);

        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind the sender");
        sender
            .send_to(
                &serde_json::to_vec(&request).expect("encode the request"),
                address,
            )
            .expect("send the incompatible request");
        sender
            .set_read_timeout(Some(Duration::from_millis(500)))
            .expect("set the response timeout");
        let mut buffer = [0; MAX_DATAGRAM_SIZE];
        let len = sender.recv(&mut buffer).expect("receive the rejection");
        let response =
            serde_json::from_slice::<Response>(&buffer[..len]).expect("decode the rejection");
        assert!(response.verify(&auth).expect("verify the rejection"));
        assert!(matches!(
            response.outcome,
            ResponseOutcome::Incompatible {
                supported_protocol,
                ..
            } if supported_protocol == PROTOCOL_VERSION
        ));
        let wire = serde_json::to_string(&response).expect("encode the rejection");
        assert!(wire.contains(&format!("\"requested_protocol\":{PROTOCOL_VERSION}")));
    }

    #[test]
    fn a_new_request_to_a_legacy_endpoint_does_not_open_a_duplicate_frontend() {
        let address = unused_address();
        let auth = test_auth();
        let legacy = UdpSocket::bind(address).expect("bind the legacy endpoint");
        let reader = legacy.try_clone().expect("clone the legacy endpoint");
        let legacy_thread = thread::spawn(move || {
            let mut buffer = [0; MAX_DATAGRAM_SIZE];
            let (len, _) = reader
                .recv_from(&mut buffer)
                .expect("receive the framed request");
            serde_json::from_slice::<IpcMessage>(&buffer[..len]).is_err()
        });

        let Prepared::Unavailable(message) = prepare_with_auth(
            address,
            Some(IpcMessage::OneClick("new-to-legacy".into())),
            Duration::from_millis(100),
            Duration::ZERO,
            &auth,
        )
        .expect("report the incompatible legacy endpoint") else {
            panic!("an incompatible legacy endpoint must not open a duplicate frontend");
        };
        assert!(legacy_thread.join().expect("join the legacy endpoint"));
        assert!(message.contains("older or incompatible UKMM"));
        assert!(message.contains("No duplicate frontend was opened"));
    }

    #[test]
    fn a_forged_acknowledgement_is_not_trusted() {
        let address = unused_address();
        let auth = test_auth();
        let rogue = UdpSocket::bind(address).expect("bind the rogue endpoint");
        let rogue_thread = thread::spawn(move || {
            let mut buffer = [0; MAX_DATAGRAM_SIZE];
            let (len, source) = rogue.recv_from(&mut buffer).expect("receive the request");
            let request =
                serde_json::from_slice::<Request>(&buffer[..len]).expect("decode the request");
            let forged = Response {
                wire_version: WIRE_VERSION,
                protocol_version: PROTOCOL_VERSION,
                owner: 1,
                id: request.id,
                outcome: ResponseOutcome::Accepted,
                proof: [0; AUTH_TAG_LENGTH],
            };
            rogue
                .send_to(
                    &serde_json::to_vec(&forged).expect("encode the forged response"),
                    source,
                )
                .expect("send the forged response");
        });

        let Prepared::Unavailable(message) = prepare_with_auth(
            address,
            Some(IpcMessage::OneClick("must-not-be-acknowledged".into())),
            Duration::from_millis(100),
            Duration::ZERO,
            &auth,
        )
        .expect("report the forged response") else {
            panic!("a forged response must not be accepted");
        };
        rogue_thread.join().expect("join the rogue endpoint");
        assert!(message.contains("authenticated acknowledgement"));
        assert!(message.contains("No duplicate frontend was opened"));
    }

    #[test]
    fn the_auth_capability_is_reused_across_processes() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let path = directory.path().join(AUTH_KEY_FILE);
        let first = load_or_create_auth_key(&path).expect("create the capability");
        let second = load_or_create_auth_key(&path).expect("reload the capability");
        assert_eq!(first.0, second.0);
    }
}
