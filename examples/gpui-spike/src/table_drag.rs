//! Probe 4: row drag sources and drop targets in a `DataTable`.
//!
//! Drops report row identity so sorted or filtered views reorder the intended mod.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, IntoElement, Render, SharedString, Stateful, Window, div};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowId(pub u64);

pub struct DragPreview {
    label: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(gpui_kit::blue())
            .text_color(gpui_kit::white())
            .child(self.label.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropRecord {
    pub dragged: RowId,
    pub target: RowId,
}

pub struct ModsDelegate {
    rows: Vec<RowId>,
    drops: Rc<RefCell<Vec<DropRecord>>>,
}

impl ModsDelegate {
    pub fn new(rows: Vec<RowId>, drops: Rc<RefCell<Vec<DropRecord>>>) -> Self {
        Self { rows, drops }
    }

    pub fn rows(&self) -> &[RowId] {
        &self.rows
    }
}

impl TableDelegate for ModsDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        2
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _cx: &App) -> Column {
        match col_ix {
            0 => Column::new("name", "Name"),
            _ => Column::new("version", "Version"),
        }
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let row = self.rows[row_ix];
        let drops = self.drops.clone();
        div()
            .id(("mod-row", row.0))
            .on_drag(row, |row: &RowId, _offset, _window, cx| {
                cx.new(|_| DragPreview { label: format!("row {}", row.0).into() })
            })
            // `drag_over` styles the row only while a `RowId` payload is over it.
            .drag_over::<RowId>(|style, _row, _window, _cx| style)
            .on_drop(cx.listener(move |_delegate, dragged: &RowId, _window, _cx| {
                drops.borrow_mut().push(DropRecord { dragged: *dragged, target: row });
            }))
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = self.rows[row_ix];
        div().child(if col_ix == 0 {
            format!("Mod {}", row.0)
        } else {
            "1.0.0".to_string()
        })
    }
}
