//! The dialog to move a folder to the archive or back, and what it tells while doing so.

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use eframe::egui::{
    Align, Button, ComboBox, Context, Frame, Id, Key, Label, Layout, Margin, Modal, Modifiers,
    ProgressBar, RichText, TextEdit, TextStyle, TopBottomPanel, Ui, WidgetInfo, WidgetType,
};

use crate::{
    archive::{self, Contents, DEFAULT_PATTERN, Date, Job, Mover, PATTERNS, Phase, Space},
    import_dialog::{dim, frame, photos, row, size, time},
    places::Places,
    share, theme,
    tools::card,
};

const WIDTH: f32 = 600.0;
/// Makes text fields as high as buttons.
const FIELD_MARGIN: Margin = Margin::symmetric(8, 5);

/// What the user wants.
#[derive(Debug, PartialEq)]
pub enum Answer {
    ChooseArchive,
    Start(Job),
}

/// What the user wants to do with the card at the bottom.
#[derive(Debug, PartialEq)]
pub enum Wish {
    Open(PathBuf),
    /// Again after an error, or after the app was closed.
    Continue(Job),
    /// Deletes what was copied so far.
    Discard(Job),
}

/// The state while the user chooses.
struct Question {
    from: PathBuf,
    /// Or back to this computer.
    to_archive: bool,
    name: String,
    with_rejected: bool,
    contents: Option<Result<Contents, String>>,
    measured: mpsc::Receiver<Result<Contents, String>>,
    /// The last target that was looked at, and what is wrong with it or how much space it has.
    checked: Option<(Job, Result<Space, String>)>,
    checking: Option<(Job, mpsc::Receiver<Result<Space, String>>)>,
}

/// Does something in the background.
fn start<T: Send + 'static>(
    ctx: &Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> mpsc::Receiver<T> {
    let (sender, receiver) = mpsc::channel();
    let ctx = ctx.clone();
    thread::spawn(move || {
        // Fails only if nobody waits for it any more.
        let _ = sender.send(work());
        ctx.request_repaint();
    });
    receiver
}

#[derive(Default)]
pub struct ArchiveDialog {
    question: Option<Question>,
    /// Why the typed folder cannot be the archive.
    error: Option<String>,
    pub mover: Option<Mover>,
}

impl ArchiveDialog {
    pub fn is_open(&self) -> bool {
        self.question.is_some()
    }

    /// Whether files are being copied or removed.
    #[cfg(test)]
    pub fn is_moving(&self) -> bool {
        (self.mover.as_ref()).is_some_and(|mover| {
            matches!(
                mover.status().phase,
                Phase::Copying | Phase::Ready | Phase::Finishing
            )
        })
    }

    /// Asks how to move this folder.
    pub fn ask(&mut self, ctx: &Context, from: PathBuf, places: &Places) {
        let folder = from.clone();
        self.error = None;
        self.question = Some(Question {
            to_archive: !places.is_archived(&from),
            name: share::name(&from),
            with_rejected: false,
            contents: None,
            measured: start(ctx, move || archive::measure(&folder)),
            checked: None,
            checking: None,
            from,
        });
    }

    pub fn show(&mut self, ctx: &Context, places: &mut Places) -> Option<Answer> {
        let question = self.question.as_mut()?;
        let mut answer = None;
        let mut close = false;
        let modal = Modal::new("archive".into()).frame(frame(ctx));
        let modal = modal.show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 10.0;
            (answer, close) = question.show(ui, places, &mut self.error);
        });
        if close || modal.should_close() || matches!(answer, Some(Answer::Start(_))) {
            self.question = None;
        }
        answer
    }
}

impl Question {
    fn receive(&mut self) {
        if let Ok(contents) = self.measured.try_recv() {
            self.contents = Some(contents);
        }
        if let Some((job, results)) = &self.checking
            && let Ok(result) = results.try_recv()
        {
            self.checked = Some((job.clone(), result));
            self.checking = None;
        }
    }

    /// Where the folder goes. `None` if that is not known yet.
    fn job(&self, places: &Places) -> Option<Result<Job, &'static str>> {
        let (root, inside) = if self.to_archive {
            let Ok(contents) = self.contents.as_ref()? else {
                return None;
            };
            // Without any photos, the year does not matter much.
            let date = contents.date.unwrap_or(EXAMPLE_DATE);
            let place = archive::place(&places.pattern, &self.name, date);
            (places.archive.clone()?, place)
        } else {
            let place = archive::place("{name}", &self.name, EXAMPLE_DATE);
            (places.new_photos.clone()?, place)
        };
        Some(inside.map(|inside| Job {
            from: self.from.clone(),
            to: root.join(inside),
            root,
            with_rejected: self.with_rejected || !self.to_archive,
            is_removing: false,
        }))
    }

    /// Returns what the user wants, and whether to close the dialog.
    fn show(
        &mut self,
        ui: &mut Ui,
        places: &mut Places,
        error: &mut Option<String>,
    ) -> (Option<Answer>, bool) {
        self.receive();
        let mut answer = None;
        let title = match self.to_archive {
            true => "Move to the archive",
            false => "Move back to this computer",
        };
        ui.label(RichText::new(title).size(18.0));
        ui.add_space(4.0);
        row(ui, "Folder", |ui| {
            // At the right, so that the path gets all the space that is left.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                match &self.contents {
                    None => ui.label(dim("Counting…")),
                    Some(Ok(contents)) => ui.label(dim(format!(
                        "{}, {}",
                        photos(contents.photos),
                        size(contents.bytes)
                    ))),
                    // Has its own line below.
                    Some(Err(_)) => ui.label(""),
                };
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let path = share::display(&self.from);
                    ui.add(Label::new(&path).truncate()).on_hover_text(path);
                });
            });
        });
        if let Some(Err(error)) = &self.contents {
            ui.label(RichText::new(error).color(theme::accent()));
        }

        if self.to_archive && places.archive.is_none() {
            ui.separator();
            ui.label("Where is your archive?");
            ui.label(dim(
                "Choose the folder for all your finished work. It can be on this computer, a USB \
                 disk or a NAS. You can change it in the settings later.",
            ));
            let mut text = std::mem::take(&mut places.archive_address);
            let id = Id::new("address of the archive");
            match folder_field(ui, id, &mut text, error, "Choose folder…", "Use") {
                Some(Folder::Choose) => answer = Some(Answer::ChooseArchive),
                Some(Folder::Typed(folder)) => {
                    text.clear();
                    *error = places.set_archive(Some(folder)).err();
                }
                None => {}
            }
            places.archive_address = text;
            let close = buttons(ui, false).1;
            return (answer, close);
        }

        row(ui, "Name", |ui| {
            let field = TextEdit::singleline(&mut self.name)
                .id(Id::new("name in the archive"))
                .margin(FIELD_MARGIN)
                .background_color(theme::field())
                .desired_width(f32::INFINITY);
            let field = ui.add(field);
            field.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, "Name"));
        });
        if self.to_archive {
            row(ui, "Place", |ui| pattern(ui, places, error));
        }
        let rejected = match &self.contents {
            Some(Ok(contents)) if self.to_archive => contents.rejected,
            _ => 0,
        };
        if rejected > 0 {
            row(ui, "", |ui| {
                let text = format!("Also move rejected photos ({rejected})");
                ui.checkbox(&mut self.with_rejected, text);
            });
        }
        let leaves_rejected = rejected > 0 && !self.with_rejected;
        let job = self.job(places);
        if let Some(Ok(job)) = &job {
            row(ui, "To", |ui| {
                let path = share::display(&job.to);
                ui.add(Label::new(&path).truncate()).on_hover_text(path);
            });
            let is_known = |known: &Job| known == job;
            if !self
                .checked
                .as_ref()
                .is_some_and(|(known, _)| is_known(known))
                && !(self.checking.as_ref()).is_some_and(|(known, _)| is_known(known))
            {
                let wanted = job.clone();
                let result = start(ui.ctx(), move || archive::check(&wanted));
                self.checking = Some((job.clone(), result));
            }
        }
        let checked = match (&self.checked, &job) {
            (Some((known, result)), Some(Ok(job))) if known == job => Some(result),
            _ => None,
        };
        let bytes = match &self.contents {
            Some(Ok(contents)) if leaves_rejected => Some(contents.bytes - contents.rejected_bytes),
            Some(Ok(contents)) => Some(contents.bytes),
            _ => None,
        };
        let mut problem = error.clone();
        match (&job, checked) {
            (Some(Err(error)), _) => problem = Some((*error).to_owned()),
            (_, Some(Err(error))) => problem = Some(error.clone()),
            (_, Some(Ok(space))) if !space.is_same_disk => {
                if let Some(free) = space.free.filter(|free| bytes.is_some_and(|b| b > *free)) {
                    problem = Some(format!("Not enough space, only {} are free", size(free)));
                }
            }
            _ if !self.to_archive && places.new_photos.is_none() => {
                let text = "Choose a folder for new photos in the settings first";
                problem = Some(text.to_owned());
            }
            _ => {}
        }
        if let Some(problem) = &problem {
            ui.label(RichText::new(problem).color(theme::accent()));
        }
        let is_remote = share::is_remote(&self.from);
        let text = match is_remote {
            _ if matches!(checked, Some(Ok(space)) if space.is_same_disk) => {
                "Both are on the same disk, so this only takes a moment."
            }
            true if leaves_rejected => {
                "The other files are copied and compared first, and then deleted from the network for \
                 good. Rejected photos stay in the old folder, as the network has no trash."
            }
            true => {
                "All files are copied and compared first. Then, the folder in the network is deleted \
                 for good, as it has no trash."
            }
            false => {
                "All files are copied and compared first. Then, the old folder goes to the trash. You \
                 can go on working meanwhile."
            }
        };
        ui.add_space(4.0);
        ui.label(dim(text).size(12.0));
        if leaves_rejected && !is_remote {
            ui.label(dim("Rejected photos go to the trash.").size(12.0));
        }
        let is_ready = problem.is_none() && bytes.is_some() && matches!(checked, Some(Ok(_)));
        let (start, close) = buttons(ui, is_ready);
        if start && let Some(Ok(job)) = job {
            return (Some(Answer::Start(job)), false);
        }
        (answer, close)
    }
}

/// Returns whether to move, and whether to close the dialog.
fn buttons(ui: &mut Ui, is_ready: bool) -> (bool, bool) {
    let mut done = (false, false);
    ui.add_space(8.0);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let clicked = ui.add_enabled(is_ready, Button::new("Move")).clicked();
        done = (clicked || enter && is_ready, ui.button("Cancel").clicked());
    });
    done
}

/// For the example in the settings.
const EXAMPLE_DATE: Date = Date {
    year: 2026,
    month: 5,
    day: 12,
};

/// Lets the user choose the names of folders in the archive.
pub fn pattern(ui: &mut Ui, places: &mut Places, error: &mut Option<String>) {
    const OWN: &str = "Own…";
    let id = Id::new("own pattern");
    let before = places.pattern.clone();
    let known = PATTERNS.iter().find(|(_, pattern)| *pattern == before);
    let mut is_own = known.is_none() || ui.data(|data| data.get_temp(id)).unwrap_or(false);
    let selected = known.filter(|_| !is_own).map_or(OWN, |(name, _)| name);
    let list = ComboBox::from_id_salt("pattern")
        .selected_text(selected)
        .width(150.0);
    let list = list.show_ui(ui, |ui| {
        for (name, pattern) in PATTERNS {
            if ui.selectable_label(name == selected, name).clicked() {
                places.pattern = pattern.to_owned();
                is_own = false;
            }
        }
        if ui.selectable_label(is_own, OWN).clicked() {
            is_own = true;
        }
    });
    (list.response).widget_info(|| {
        WidgetInfo::labeled(WidgetType::ComboBox, true, format!("Place: {selected}"))
    });
    ui.data_mut(|data| data.insert_temp(id, is_own));
    if is_own {
        let field = TextEdit::singleline(&mut places.pattern)
            .id(Id::new("pattern text"))
            .margin(FIELD_MARGIN)
            .background_color(theme::field())
            .desired_width(180.0);
        let hint = "{year}, {month}, {date} and {name} are replaced. A slash makes a folder.";
        ui.add(field).on_hover_text(hint);
    }
    if places.pattern != before {
        *error = places.save().err();
    }
}

/// An example of the pattern.
pub fn example(places: &Places) -> Result<String, &'static str> {
    let path = archive::place(&places.pattern, "Coast", EXAMPLE_DATE)?;
    Ok(path.display().to_string())
}

/// Puts back the default if the user has left a pattern that does not work.
pub fn valid_pattern(pattern: &str) -> String {
    match archive::place(pattern, "Coast", EXAMPLE_DATE) {
        Ok(_) => pattern.to_owned(),
        Err(_) => DEFAULT_PATTERN.to_owned(),
    }
}

/// How the user gives a folder.
pub enum Folder {
    /// With the dialog of the system.
    Choose,
    Typed(PathBuf),
}

/// A button to choose a folder, and a field to type its path or address.
pub fn folder_field(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    error: &mut Option<String>,
    choose: &str,
    add: &str,
) -> Option<Folder> {
    let mut folder = None;
    ui.horizontal(|ui| {
        if ui.button(choose).clicked() {
            folder = Some(Folder::Choose);
        }
        ui.label(dim("or"));
        let hint = RichText::new("smb://server/photos").color(theme::text_dim());
        // The button after it ends at the right edge.
        let font = TextStyle::Button.resolve(ui.style());
        let name = (ui.painter()).layout_no_wrap(add.to_owned(), font, theme::text());
        let spacing = ui.spacing();
        let button = name.size().x + 2.0 * spacing.button_padding.x + spacing.item_spacing.x;
        let width = ui.available_width() - button - FIELD_MARGIN.sum().x;
        let field = TextEdit::singleline(text)
            .id(id)
            .margin(FIELD_MARGIN)
            .hint_text(hint)
            .background_color(theme::field())
            .desired_width(width);
        let field = ui.add(field);
        if field.changed() {
            *error = None;
        }
        let has_text = !text.trim().is_empty();
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let add = ui.add_enabled(has_text, Button::new(add));
        if add.clicked() || enter && has_text {
            match share::parse(text) {
                Some(typed) => folder = Some(Folder::Typed(typed)),
                None => {
                    let text = "This is no folder. Write the whole path, or smb:// with the server \
                                and the name of the share.";
                    *error = Some(text.to_owned());
                }
            }
        }
    });
    if let Some(error) = error {
        ui.label(RichText::new(&*error).color(theme::accent()));
    }
    folder
}

/// The card at the bottom while a folder is moved, until the user has read the result. `waiting` is
/// a job from before the app was closed.
pub fn status(ui: &mut Ui, dialog: &mut ArchiveDialog, waiting: Option<&Job>) -> Option<Wish> {
    if dialog.mover.is_none() && waiting.is_none() {
        return None;
    }
    let margin = Margin {
        top: 8,
        ..Margin::ZERO
    };
    let mut wish = None;
    TopBottomPanel::bottom("archive status")
        .frame(Frame::new().inner_margin(margin))
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let mut close = false;
                wish = match (&dialog.mover, waiting) {
                    (Some(mover), _) => running(ui, mover, &mut close),
                    (None, Some(job)) => {
                        let name = share::name(&job.to);
                        ui.label(format!("Moving \"{name}\" is not finished"));
                        let text = match job.is_removing {
                            true => "Only the old folder may have to be removed.",
                            false => "The old folder is still complete.",
                        };
                        ui.label(dim(text).size(11.0));
                        go_on(ui, job, "Continue")
                    }
                    (None, None) => None,
                };
                if close {
                    dialog.mover = None;
                }
            });
        });
    wish
}

fn go_on(ui: &mut Ui, job: &Job, name: &str) -> Option<Wish> {
    let mut wish = None;
    ui.horizontal_wrapped(|ui| {
        if ui.button(name).clicked() {
            wish = Some(Wish::Continue(job.clone()));
        }
        let hint = "Deletes what was copied so far. The photos stay where they were.";
        if ui.button("Do not move").on_hover_text(hint).clicked() {
            wish = Some(Wish::Discard(job.clone()));
        }
    });
    wish
}

fn running(ui: &mut Ui, mover: &Mover, close: &mut bool) -> Option<Wish> {
    let status = mover.status();
    let name = share::name(&mover.job.to);
    let note = |ui: &mut Ui, text: &str| {
        ui.label(RichText::new(text).size(11.0).color(theme::accent()));
    };
    let text = match status.phase {
        Phase::Done => {
            ui.label(format!("Moved \"{name}\""));
            if let Some(problem) = &status.problem {
                note(ui, problem);
            }
            let mut wish = None;
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open").clicked() {
                    wish = Some(Wish::Open(mover.job.to.clone()));
                }
                *close = ui.button("Close").clicked() || wish.is_some();
            });
            return wish;
        }
        Phase::Failed => {
            ui.label(format!("Could not move \"{name}\""));
            note(ui, status.problem.as_deref().unwrap_or_default());
            return go_on(ui, &mover.job, "Try again");
        }
        Phase::Cancelled => return None,
        _ if mover.is_cancelled() => "Stopping…".to_owned(),
        Phase::Copying => format!("Moving \"{name}\""),
        Phase::Ready => format!("Moving \"{name}\": waiting for other work"),
        Phase::Finishing => format!("Moving \"{name}\": finishing"),
    };
    let can_cancel = !mover.is_cancelled() && status.phase != Phase::Finishing;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let cancel = ui.add_enabled(can_cancel, Button::new("Cancel").small());
            cancel.widget_info(|| {
                WidgetInfo::labeled(WidgetType::Button, can_cancel, "Cancel moving")
            });
            if cancel.clicked() {
                mover.cancel();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(text).truncate());
            });
        });
    });
    let part = status.bytes as f32 / status.total_bytes.max(1) as f32;
    ui.add(ProgressBar::new(part).desired_height(6.0));
    let mut text = Path::new(&status.current).display().to_string();
    if status.phase == Phase::Copying
        && let Some(left) = mover.time_left(&status)
    {
        text = format!("{} · {text}", time(left));
    }
    ui.add(Label::new(dim(text).size(11.0)).truncate());
    None
}
