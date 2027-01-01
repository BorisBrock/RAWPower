//! Pastes copied edits to several photos at once: the dialog, and what reads their other edits.

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use eframe::egui::{
    Align, Button, Context, Frame, Grid, Key, Layout, Margin, Modal, Modifiers, RichText,
    ScrollArea, Ui, vec2,
};

use crate::{
    file_name,
    sidecar::{self, Edits},
    theme,
    tools::{Values, card, copied_tools, unedited},
};

const WIDTH: f32 = 400.0;

/// Photos to choose from, with a name for all of them together.
pub type Scope = (String, Vec<PathBuf>);

/// What the user wants.
pub struct Order {
    pub photos: Vec<PathBuf>,
    /// The names of the tools.
    pub tools: Vec<&'static str>,
}

pub struct PasteDialog {
    /// The name of the photo the edits are from.
    from: String,
    scopes: Vec<Scope>,
    scope: usize,
    /// All tools, and whether their edits are pasted.
    tools: Vec<(&'static str, bool)>,
}

impl PasteDialog {
    /// Starts with the tools that were used. The others would only reset the photos.
    pub fn new(from: &Path, values: &Values, scopes: Vec<Scope>) -> Self {
        Self {
            from: file_name(from),
            // The first one is the current photo, for which there is a faster way.
            scope: usize::from(scopes.len() > 1),
            scopes,
            tools: copied_tools(values, &unedited(from)),
        }
    }

    /// Returns `None` while the dialog stays open, and `Some(None)` if the user cancels.
    pub fn show(&mut self, ctx: &Context) -> Option<Option<Order>> {
        // Otherwise, Enter belongs to a button.
        let enter = ctx.memory(|m| m.focused()).is_none()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let frame = Frame::popup(&ctx.style())
            .fill(theme::background())
            .inner_margin(Margin::same(16));
        let (mut confirmed, mut cancelled) = (enter, false);
        let modal = Modal::new("paste".into()).frame(frame).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(RichText::new(format!("Paste the edits of {}", self.from)).size(18.0));
            // Small windows have no room for everything.
            ScrollArea::vertical()
                .max_height(ctx.content_rect().height() - 130.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    card(ui, |ui| {
                        for (i, (name, _)) in self.scopes.iter().enumerate() {
                            ui.radio_value(&mut self.scope, i, name);
                        }
                    });
                    card(ui, |ui| choose_tools(ui, &mut self.tools));
                });
            let layout = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(vec2(WIDTH, 26.0), layout, |ui| {
                let text = match self.scopes[self.scope].1.len() {
                    1 => "Paste to 1 photo".to_owned(),
                    count => format!("Paste to {count} photos"),
                };
                let text = RichText::new(text).color(theme::on_accent());
                let button = Button::new(text).fill(theme::accent());
                confirmed |= ui.add_enabled(self.is_ready(), button).clicked();
                cancelled = ui.button("Cancel").on_hover_text("Esc").clicked();
                if !self.is_ready() {
                    ui.label(RichText::new("Choose a tool").color(theme::accent()));
                }
            });
        });
        if confirmed && self.is_ready() {
            let chosen = self.tools.iter().filter(|(_, chosen)| *chosen);
            return Some(Some(Order {
                photos: self.scopes[self.scope].1.clone(),
                tools: chosen.map(|(name, _)| *name).collect(),
            }));
        }
        (cancelled || modal.should_close()).then_some(None)
    }

    fn is_ready(&self) -> bool {
        self.tools.iter().any(|(_, chosen)| *chosen)
    }
}

fn choose_tools(ui: &mut Ui, tools: &mut [(&'static str, bool)]) {
    ui.horizontal(|ui| {
        ui.label("Tools");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (name, chosen) in [("None", false), ("All", true)] {
                if ui.small_button(name).clicked() {
                    tools.iter_mut().for_each(|tool| tool.1 = chosen);
                }
            }
        });
    });
    // Down the first column, and then the second one, as in the panel.
    let rows = tools.len().div_ceil(2);
    let (left, right) = tools.split_at_mut(rows);
    Grid::new("tools").min_col_width(170.0).show(ui, |ui| {
        let mut right = right.iter_mut();
        for (name, chosen) in left {
            ui.checkbox(chosen, *name);
            if let Some((name, chosen)) = right.next() {
                ui.checkbox(chosen, *name);
            }
            ui.end_row();
        }
    });
    let note = "These replace the same tools of the other photos. All others stay as they are, \
        also the crop, layers and removed spots.";
    ui.label(RichText::new(note).size(11.0).color(theme::text_dim()));
}

/// Reads what the photos have already, which can take a while for many of them.
pub struct Paster {
    pub values: Values,
    pub tools: Vec<&'static str>,
    results: mpsc::Receiver<Vec<(PathBuf, Result<Edits, String>)>>,
}

impl Paster {
    pub fn start(ctx: &Context, order: Order, values: Values) -> Self {
        let (sender, results) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let photos = order.photos.into_iter();
            let read = photos.map(|photo| {
                let edits = sidecar::load(&photo);
                (photo, edits)
            });
            // Fails only when the app is closing.
            let _ = sender.send(read.collect());
            ctx.request_repaint();
        });
        Self {
            values,
            tools: order.tools,
            results,
        }
    }

    /// All photos with their edits, once they are read. `wait` is for closing the app.
    pub fn result(&self, wait: bool) -> Option<Vec<(PathBuf, Result<Edits, String>)>> {
        match wait {
            true => self.results.recv().ok(),
            false => self.results.try_recv().ok(),
        }
    }
}

/// Tells what happened. Returns whether the user has read it.
pub fn status(ui: &mut Ui, text: &str) -> bool {
    let mut clicked = false;
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.label(text);
        clicked = ui.add(Button::new("OK").small()).clicked();
    });
    clicked
}
