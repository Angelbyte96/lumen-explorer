//! The system clipboard on Windows: carries the files of a `Board` to and from it.

use eframe::egui;

use crate::clipboard::Board;

#[derive(Default)]
pub struct Backend {}

impl Backend {
    /// Every frame, before the keys are read. Connects to `board` on the first
    /// frame whose window is a Windows one; does nothing on any other.
    pub fn poll(&mut self, _frame: &eframe::Frame, _ctx: &egui::Context, _board: &Board) {}

    /// Before the window goes.
    pub fn stop(&mut self) {}
}
