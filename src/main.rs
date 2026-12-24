#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use easy_nvtt::{self as core, Event, Format, Outcome, Quality, Settings, Texture};
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
    Arc,
};

const MINT: Color32 = Color32::from_rgb(151, 241, 61);
const CYAN: Color32 = Color32::from_rgb(90, 203, 246);
const PURPLE: Color32 = Color32::from_rgb(184, 143, 255);
const MUTED: Color32 = Color32::from_rgb(144, 156, 177);
const BG: Color32 = Color32::from_rgb(11, 15, 23);
const PANEL: Color32 = Color32::from_rgb(20, 27, 39);
const LINE: Color32 = Color32::from_rgb(45, 55, 72);
const RED: Color32 = Color32::from_rgb(255, 117, 127);
fn fmt_color(f: Format) -> Color32 {
    match f {
        Format::Bc7 => MINT,
        Format::Bc5 => PURPLE,
        Format::Bc4 => CYAN,
    }
}
fn size(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.2} MiB", n as f64 / 1048576.)
    } else {
        format!("{:.1} KiB", n as f64 / 1024.)
    }
}
fn txt(s: impl Into<String>, color: Color32) -> RichText {
    RichText::new(s).color(color)
}
fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(10)
        .inner_margin(14)
}
fn section(ui: &mut egui::Ui, num: &str, title: &str) {
    ui.horizontal(|ui| {
        ui.label(txt(num, MINT).monospace().strong());
        ui.label(RichText::new(title).size(17.).strong());
    });
    ui.add_space(6.);
}
fn dialog_folder() -> Option<PathBuf> {
    rfd::FileDialog::new().pick_folder()
}
fn path_label(ui: &mut egui::Ui, p: &Path) {
    ui.add(
        egui::Label::new(
            txt(
                if p.as_os_str().is_empty() {
                    "Not selected".to_string()
                } else {
                    p.display().to_string()
                },
                MUTED,
            )
            .size(11.),
        )
        .wrap(),
    );
}
#[derive(Clone, Debug)]
enum Status {
    Queued,
    Working,
    Done(u64, u64),
    Skipped,
    Failed(String),
    Cancelled,
}
impl Status {
    fn text(&self) -> (&str, Color32) {
        match self {
            Self::Queued => ("QUEUED", MUTED),
            Self::Working => ("ENCODING", CYAN),
            Self::Done(_, _) => ("COMPLETE", MINT),
            Self::Skipped => ("SKIPPED", MUTED),
            Self::Failed(_) => ("FAILED", RED),
            Self::Cancelled => ("CANCELLED", RED),
        }
    }
}
enum WorkerMessage {
    Event(Event),
    Error(String),
}
struct Preview {
    src: Result<egui::TextureHandle, String>,
    dst: Option<Result<egui::TextureHandle, String>>,
}
fn preview(ctx: &egui::Context, p: &Path) -> Result<egui::TextureHandle, String> {
    let info = core::dds_info(p).map_err(|e| e.to_string())?;
    if info.width > 4096
        || info.height > 4096
        || std::fs::metadata(p).map_err(|e| e.to_string())?.len() > 64 * 1024 * 1024
    {
        return Err("Preview limit: 4096 px / 64 MiB".into());
    }
    use image_dds::ddsfile::{Caps2, D3D10ResourceDimension, MiscFlag};
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(p)
        .map_err(|e| e.to_string())?
        .take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > 64 * 1024 * 1024 {
        return Err("Preview limit: 64 MiB".into());
    }
    let dds = image_dds::ddsfile::Dds::read(data.as_slice()).map_err(|e| e.to_string())?;
    // DX10 cubemaps can advertise array_size=1, but contain six faces.
    if dds.get_num_array_layers() != 1
        || dds.get_depth() != 1
        || dds.header.caps2.intersects(Caps2::CUBEMAP | Caps2::VOLUME)
        || dds.header10.as_ref().is_some_and(|h| {
            h.misc_flag.contains(MiscFlag::TEXTURECUBE)
                || h.resource_dimension != D3D10ResourceDimension::Texture2D
        })
    {
        return Err("Array / cubemap / volume preview not supported".into());
    }
    let max_mips = 32 - info.width.max(info.height).leading_zeros();
    if dds.get_num_mipmap_levels() == 0 || dds.get_num_mipmap_levels() > max_mips {
        return Err("Invalid DDS mipmap count".into());
    }
    let image = image_dds::image_from_dds(&dds, 0).map_err(|e| e.to_string())?;
    let image = image_dds::image::imageops::thumbnail(&image, 512, 512);
    let color = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    Ok(ctx.load_texture(p.to_string_lossy(), color, egui::TextureOptions::LINEAR))
}
struct Studio {
    input: PathBuf,
    settings: Settings,
    textures: Vec<Texture>,
    states: Vec<Status>,
    selected: Option<usize>,
    query: String,
    notice: String,
    preview: Option<Preview>,
    receiver: Option<Receiver<WorkerMessage>>,
    cancel: Arc<AtomicBool>,
    demo: bool,
}
impl Default for Studio {
    fn default() -> Self {
        Self {
            input: PathBuf::new(),
            settings: Settings {
                exporter: PathBuf::new(),
                output: PathBuf::new(),
                quality: Quality::Normal,
                mipmaps: true,
                legacy_effects: false,
            },
            textures: vec![],
            states: vec![],
            selected: None,
            query: String::new(),
            notice: "Select or drop a folder containing DDS textures.".into(),
            preview: None,
            receiver: None,
            cancel: Arc::new(AtomicBool::new(false)),
            demo: false,
        }
    }
}
impl Studio {
    fn load(&mut self, path: PathBuf, ctx: &egui::Context) {
        match core::scan(&path) {
            Ok((files, warnings)) => {
                self.input = path;
                self.notice = if warnings.is_empty() {
                    format!(
                        "{} textures ready. Review format choices before encoding.",
                        files.len()
                    )
                } else {
                    format!(
                        "{} textures ready; {} invalid DDS files skipped. {}",
                        files.len(),
                        warnings.len(),
                        warnings.first().unwrap_or(&String::new())
                    )
                };
                self.states = vec![Status::Queued; files.len()];
                self.textures = files;
                self.selected = if self.textures.is_empty() {
                    None
                } else {
                    Some(0)
                };
                self.load_preview(ctx);
            }
            Err(e) => self.notice = format!("Can't scan folder: {e}"),
        }
    }
    fn load_preview(&mut self, ctx: &egui::Context) {
        self.preview = self.selected.and_then(|i| self.textures.get(i)).map(|t| {
            let dest = self
                .settings
                .output
                .join(t.path.file_name().unwrap_or_default());
            Preview {
                src: preview(ctx, &t.path),
                dst: if matches!(
                    self.states.get(self.selected.unwrap()),
                    Some(Status::Done(_, _))
                ) {
                    Some(preview(ctx, &dest))
                } else {
                    None
                },
            }
        });
    }
    fn start(&mut self, ctx: &egui::Context) {
        if let Err(e) = core::validate(&self.input, &self.settings.output) {
            self.notice = e.to_string();
            return;
        }
        if !self.settings.exporter.is_file() {
            self.notice = "Select the installed nvtt_export.exe before encoding.".into();
            return;
        }
        self.states.fill(Status::Queued);
        self.preview = None;
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.cancel = Arc::new(AtomicBool::new(false));
        let input = self.input.clone();
        let settings = self.settings.clone();
        let textures = self.textures.clone();
        let cancel = self.cancel.clone();
        let ctx = ctx.clone();
        self.notice = "Encoding in the background. Your original files remain untouched.".into();
        std::thread::spawn(move || {
            if let Err(e) = core::run(&input, &textures, &settings, &cancel, |event| {
                let _ = tx.send(WorkerMessage::Event(event));
                ctx.request_repaint();
            }) {
                let _ = tx.send(WorkerMessage::Error(e.to_string()));
                ctx.request_repaint();
            }
        });
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let mut messages = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.receiver {
            loop {
                match rx.try_recv() {
                    Ok(m) => messages.push(m),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        let mut finished = false;
        for msg in messages {
            match msg {
                WorkerMessage::Error(e) => {
                    self.notice = e;
                    finished = true;
                }
                WorkerMessage::Event(Event::Started(i)) => {
                    self.states[i] = Status::Working;
                }
                WorkerMessage::Event(Event::Finished(i, result)) => {
                    self.states[i] = match result {
                        Outcome::Done { before, after } => Status::Done(before, after),
                        Outcome::Skipped => Status::Skipped,
                        Outcome::Failed(e) => Status::Failed(e),
                        Outcome::Cancelled => Status::Cancelled,
                    };
                }
                WorkerMessage::Event(Event::Complete) => {
                    self.notice = if self.cancel.load(Ordering::Relaxed) {
                        "Stopped. Completed outputs preserved.".into()
                    } else {
                        "Batch complete. Select an entry to compare its output.".into()
                    };
                    finished = true;
                }
            }
        }
        if finished || disconnected {
            if disconnected && !finished {
                self.notice = "Compression worker ended unexpectedly.".into();
            }
            self.receiver = None;
            for s in &mut self.states {
                if matches!(s, Status::Working) {
                    *s = Status::Failed("Worker ended unexpectedly".into());
                }
            }
            self.load_preview(ctx);
        }
    }
    fn sidebar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        section(ui, "01", "Source & destination");
        card().show(ui, |ui| {
            ui.add_enabled_ui(self.receiver.is_none(), |ui| {
                ui.label(txt("SOURCE DDS FOLDER", MUTED).size(11.).strong());
                path_label(ui, &self.input);
                if ui.button("Browse source folder").clicked() {
                    if let Some(p) = dialog_folder() {
                        self.demo = false;
                        self.load(p, ctx);
                    }
                }
                ui.add_space(10.);
                ui.separator();
                ui.add_space(8.);
                ui.label(txt("OUTPUT FOLDER", MUTED).size(11.).strong());
                path_label(ui, &self.settings.output);
                if ui.button("Choose output folder").clicked() {
                    if let Some(p) = dialog_folder() {
                        self.settings.output = p;
                        self.states.fill(Status::Queued);
                        self.load_preview(ctx);
                    }
                }
            });
        });
        ui.add_space(18.);
        section(ui, "02", "Compression engine");
        card().show(ui,|ui|{
            ui.add_enabled_ui(self.receiver.is_none(),|ui|{
                ui.label(txt("NVIDIA EXPORTER",MUTED).size(11.).strong());path_label(ui,&self.settings.exporter);
                if ui.button("Locate nvtt_export").clicked(){if let Some(p)=rfd::FileDialog::new().pick_file(){self.settings.exporter=p;}}
                ui.add_space(10.);
                ui.label(txt("ENCODING QUALITY",MUTED).size(11.).strong());
                egui::ComboBox::from_id_salt("quality").selected_text(self.settings.quality.arg()).width(ui.available_width()-12.).show_ui(ui,|ui|{for q in Quality::ALL {ui.selectable_value(&mut self.settings.quality,q,q.arg());}});
                ui.checkbox(&mut self.settings.mipmaps,"Regenerate mipmaps");
                ui.checkbox(&mut self.settings.legacy_effects,"Legacy sharpening / effects").on_hover_text("Passes the original batch script's serialized effect and zcmp settings. Off by default for neutral output.");
            });
        });
        ui.add_space(18.);
        section(ui, "03", "Run & protect");
        card().show(ui, |ui| {
            ui.label(
                txt("NO OVERWRITE / STAGED EXPORTS", MINT)
                    .size(10.)
                    .strong(),
            );
            ui.label(
                txt(
                    "Existing destinations are skipped. Inputs are never changed.",
                    MUTED,
                )
                .size(12.),
            );
            ui.add_space(10.);
            if self.receiver.is_some() {
                if ui
                    .add_sized(
                        [ui.available_width(), 36.],
                        egui::Button::new("Cancel batch").fill(RED),
                    )
                    .clicked()
                {
                    self.cancel.store(true, Ordering::Relaxed);
                    self.notice = "Stopping exporter safely...".into();
                }
            } else {
                let ready = !self.textures.is_empty()
                    && !self.settings.output.as_os_str().is_empty()
                    && self.settings.exporter.is_file()
                    && !self.demo;
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new(RichText::new("START COMPRESSION").color(BG).strong())
                            .fill(MINT)
                            .min_size(Vec2::new(ui.available_width(), 38.)),
                    )
                    .clicked()
                {
                    self.start(ctx);
                }
                if !ready {
                    ui.label(txt("Select source, output and exporter.", MUTED).size(10.));
                }
            }
        });
    }
    fn inspect(&mut self, ui: &mut egui::Ui) {
        section(ui, "05", "Texture inspector");
        card().show(ui, |ui| {
            if let Some(i) = self.selected {
                let t = &self.textures[i];
                ui.label(RichText::new(t.name()).strong());
                ui.label(
                    txt(
                        format!(
                            "{} × {} px   |   {} mips",
                            t.info.width, t.info.height, t.info.mips
                        ),
                        MUTED,
                    )
                    .size(12.),
                );
                ui.label(txt(t.format.label(), fmt_color(t.format)).strong());
                ui.add_space(8.);
                if let Some(p) = &self.preview {
                    ui.label(txt("ORIGINAL", MUTED).size(10.).strong());
                    display_preview(ui, &p.src);
                    ui.add_space(8.);
                    ui.label(txt("ENCODED OUTPUT", MUTED).size(10.).strong());
                    if let Some(out) = &p.dst {
                        display_preview(ui, out);
                    } else {
                        ui.label(txt("Available after a successful export.", MUTED).size(12.));
                    }
                }
                if let Status::Done(before, after) = self.states[i] {
                    ui.label(txt(format!("{}  →  {}", size(before), size(after)), MINT));
                }
                if let Status::Failed(ref e) = self.states[i] {
                    ui.label(txt(e, RED).size(12.));
                }
            } else {
                ui.label(txt(
                    "Select a texture from the queue to view its dimensions and preview.",
                    MUTED,
                ));
            }
        });
    }
    fn queue(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        section(ui, "04", "Texture queue");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Search filenames…")
                    .desired_width(200.),
            );
            if ui
                .add_enabled(self.receiver.is_none(), egui::Button::new("Rescan"))
                .clicked()
                && !self.input.as_os_str().is_empty()
            {
                self.load(self.input.clone(), ctx);
            }
            ui.label(
                txt(format!("{} FILES", self.textures.len()), MUTED)
                    .size(10.)
                    .strong(),
            );
        });
        ui.add_space(8.);
        if self.textures.is_empty() {
            card().show(ui, |ui| {
                ui.add_space(25.);
                ui.vertical_centered(|ui| {
                    ui.label(txt("DROP A DDS FOLDER", MINT).size(22.).strong());
                    ui.label(txt("or browse for textures in the sidebar", MUTED));
                });
                ui.add_space(30.);
            });
            return;
        }
        let q = self.query.to_ascii_lowercase();
        let indices: Vec<usize> = self
            .textures
            .iter()
            .enumerate()
            .filter(|(_, t)| t.name().to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();
        let mut sel = None;
        egui::ScrollArea::vertical()
            .id_salt("files")
            .max_height(380.)
            .show_rows(ui, 47., indices.len(), |ui, range| {
                for n in range {
                    let i = indices[n];
                    let t = &mut self.textures[i];
                    let selected = self.selected == Some(i);
                    egui::Frame::new()
                        .fill(if selected {
                            Color32::from_rgb(35, 51, 43)
                        } else if n % 2 == 0 {
                            PANEL
                        } else {
                            BG
                        })
                        .corner_radius(6)
                        .inner_margin(7)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.radio(selected, "").clicked() {
                                    sel = Some(i);
                                }
                                ui.vertical(|ui| {
                                    let name = t.name();
                                    let shown = if name.chars().count() > 26 {
                                        format!("{}…", name.chars().take(25).collect::<String>())
                                    } else {
                                        name.clone()
                                    };
                                    if ui
                                        .selectable_label(selected, RichText::new(shown).strong())
                                        .on_hover_text(&name)
                                        .clicked()
                                    {
                                        sel = Some(i);
                                    }
                                    ui.label(
                                        txt(
                                            format!(
                                                "{} × {} • {}",
                                                t.info.width,
                                                t.info.height,
                                                size(t.bytes)
                                            ),
                                            MUTED,
                                        )
                                        .size(10.),
                                    );
                                });
                                let previous_format=t.format;
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let (status, color) = self.states[i].text();
                                        ui.label(txt(status, color).size(10.).strong());
                                        ui.add_enabled_ui(self.receiver.is_none(), |ui| {
                                            egui::ComboBox::from_id_salt(("fmt", i))
                                                .selected_text(txt(
                                                    t.format.arg().to_uppercase(),
                                                    fmt_color(t.format),
                                                ))
                                                .width(45.)
                                                .show_ui(ui, |ui| {
                                                    for f in Format::ALL {
                                                        ui.selectable_value(
                                                            &mut t.format,
                                                            f,
                                                            f.label(),
                                                        );
                                                    }
                                                });
                                        });
                                    },
                                );
                                if t.format!=previous_format {
                                    self.states[i]=Status::Queued;
                                    sel=Some(i);
                                    self.notice="Format selection changed. Existing output files will still be skipped.".into();
                                }
                            });
                        });
                }
            });
        if let Some(i) = sel {
            self.selected = Some(i);
            self.load_preview(ctx);
        }
        ui.add_space(8.);
        ui.label(txt("Automatic format choices are filename heuristics, not image analysis. Override any row.",MUTED).size(11.));
    }
}
fn display_preview(ui: &mut egui::Ui, p: &Result<egui::TextureHandle, String>) {
    match p {
        Ok(t) => {
            ui.add(egui::Image::new(t).max_size(Vec2::new(ui.available_width(), 158.)));
        }
        Err(e) => {
            ui.label(txt(format!("Preview unavailable: {e}"), MUTED).size(11.));
        }
    }
}
impl Studio {
    fn draw(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
        if self.receiver.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.receiver.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.cancel.store(true, Ordering::Relaxed);
            self.notice = "Stopping engine before closing. Close again once stopped.".into();
        }
        if self.receiver.is_none() {
            if let Some(p) = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()))
            {
                let p = if p.is_dir() {
                    Some(p)
                } else {
                    p.parent().map(Path::to_owned)
                };
                if let Some(p) = p {
                    self.demo = false;
                    self.load(p, ctx);
                }
            }
        }
        egui::TopBottomPanel::top("brand")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(14))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(44.), egui::Sense::hover());
                    let c = r.center();
                    let p = |x: f32, y: f32| c + egui::vec2(x, y);
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![p(-17., -6.), p(0., -16.), p(17., -6.), p(0., 4.)],
                        MINT,
                        Stroke::NONE,
                    ));
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![p(-17., -3.), p(0., 7.), p(0., 18.), p(-17., 8.)],
                        Color32::from_rgb(59, 109, 48),
                        Stroke::NONE,
                    ));
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![p(0., 7.), p(17., -3.), p(17., 8.), p(0., 18.)],
                        Color32::from_rgb(109, 186, 44),
                        Stroke::NONE,
                    ));
                    ui.vertical(|ui| {
                        ui.label(RichText::new("TEXTURE / STUDIO").size(23.).strong());
                        ui.label(
                            txt("EASY NVTT  •  NATIVE RUST PIPELINE", MUTED)
                                .size(10.)
                                .strong(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            txt(
                                if self.demo {
                                    "SYNTHETIC DEMO / NO ENCODER"
                                } else if self.settings.exporter.is_file() {
                                    "EXPORTER SELECTED"
                                } else {
                                    "SETUP REQUIRED"
                                },
                                if self.settings.exporter.is_file() {
                                    MINT
                                } else {
                                    CYAN
                                },
                            )
                            .strong()
                            .size(11.),
                        );
                    });
                });
            });
        egui::TopBottomPanel::bottom("footer")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(10))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(txt("STATUS", MINT).monospace().strong().size(10.));
                    ui.label(txt(&self.notice, MUTED).size(12.));
                });
            });
        egui::SidePanel::left("settings")
            .exact_width(255.)
            .frame(egui::Frame::new().fill(BG).inner_margin(14))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.sidebar(ui, ctx));
            });
        egui::SidePanel::right("inspect")
            .exact_width(260.)
            .frame(egui::Frame::new().fill(BG).inner_margin(14))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.inspect(ui));
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(14))
            .show(ctx, |ui| {
                ui.label(txt("BATCH WORKSPACE", MUTED).size(10.).strong());
                ui.label(RichText::new("Make every byte count.").size(26.).strong());
                ui.add_space(12.);
                let mut done = 0;
                let mut failed = 0;
                let mut skipped = 0;
                let mut before = 0u64;
                let mut after = 0u64;
                for s in &self.states {
                    match s {
                        Status::Done(b, a) => {
                            done += 1;
                            before = before.saturating_add(*b);
                            after = after.saturating_add(*a)
                        }
                        Status::Failed(_) | Status::Cancelled => failed += 1,
                        Status::Skipped => skipped += 1,
                        _ => (),
                    }
                }
                ui.columns(3, |cols| {
                    for (col, (title, value, color)) in cols.iter_mut().zip([
                        ("QUEUED", format!("{}", self.textures.len()), CYAN),
                        ("COMPLETE", format!("{done}"), MINT),
                        (
                            "SIZE DELTA",
                            if before == 0 {
                                "—".to_string()
                            } else {
                                format!("{:+.1}%", (after as f64 / before as f64 - 1.) * 100.)
                            },
                            MINT,
                        ),
                    ]) {
                        card().show(col, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(txt(title, MUTED).size(10.).strong());
                            ui.label(txt(value, color).size(25.).strong());
                        });
                    }
                });
                ui.add_space(10.);
                let progress = if self.textures.is_empty() {
                    0.
                } else {
                    (done + failed + skipped) as f32 / self.textures.len() as f32
                };
                ui.add(
                    egui::ProgressBar::new(progress)
                        .fill(MINT)
                        .desired_height(7.),
                );
                ui.horizontal(|ui| {
                    ui.label(txt(format!("{done} complete"), MINT).size(11.));
                    ui.label(txt(format!("{skipped} skipped"), MUTED).size(11.));
                    ui.label(
                        txt(
                            format!("{failed} failed or cancelled"),
                            if failed > 0 { RED } else { MUTED },
                        )
                        .size(11.),
                    );
                });
                ui.add_space(20.);
                self.queue(ui, ctx);
            });
    }
}
impl eframe::App for Studio {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.draw(ctx);
    }
}
fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let demo = args
        .next()
        .filter(|a| a == "--demo")
        .and_then(|_| args.next())
        .map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1220., 820.])
            .with_position([0., 0.])
            .with_min_inner_size([1000., 650.]),
        ..Default::default()
    };
    eframe::run_native(
        "EasyNVTT | Texture Studio",
        options,
        Box::new(move |cc| {
            let mut style = (*cc.egui_ctx.style()).clone();
            style.visuals = egui::Visuals::dark();
            style.visuals.panel_fill = BG;
            style.visuals.window_fill = PANEL;
            style.visuals.widgets.inactive.bg_fill = PANEL;
            style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(44, 59, 48);
            style.visuals.selection.bg_fill = Color32::from_rgb(53, 76, 45);
            style.visuals.override_text_color = Some(Color32::from_rgb(233, 238, 247));
            style.spacing.item_spacing = Vec2::new(8., 7.);
            cc.egui_ctx.set_style(style);
            let mut app = Studio::default();
            if let Some(p) = demo {
                app.load(p, &cc.egui_ctx);
                app.demo = true;
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn populated_workspace_renders_a_frame() {
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("nvtt-ui-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("brick_albedo.dds");
        let mut b = Vec::new();
        b.extend(b"DDS ");
        for v in [
            124u32, 0x100f, 4, 4, 16, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32, 0x41, 0, 32,
            0xff0000, 0xff00, 0xff, 0xff000000, 0x1000, 0, 0, 0, 0,
        ] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0, 0, 255, 255].repeat(16));
        std::fs::write(&p, b).unwrap();
        let mut app = Studio::default();
        app.load(dir.clone(), &ctx);
        assert!(
            app.preview.as_ref().unwrap().src.is_ok(),
            "preview could not decode legacy DDS"
        );
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1220., 820.),
            )),
            ..Default::default()
        };
        let result = ctx.run(raw, |ctx| app.draw(ctx));
        assert!(result.shapes.len() > 50);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn preview_rejects_dx10_cube_and_bad_mipmap_count() {
        use image_dds::ddsfile::{D3D10ResourceDimension, Dds, DxgiFormat, NewDxgiParams};
        let ctx = egui::Context::default();
        let dir =
            std::env::temp_dir().join(format!("nvtt-preview-regression-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cube.dds");
        let mut cube = Dds::new_dxgi(NewDxgiParams {
            height: 4,
            width: 4,
            depth: None,
            format: DxgiFormat::R8G8B8A8_UNorm,
            mipmap_levels: Some(1),
            array_layers: Some(1),
            caps2: None,
            is_cubemap: true,
            resource_dimension: D3D10ResourceDimension::Texture2D,
            alpha_mode: image_dds::ddsfile::AlphaMode::Straight,
        })
        .unwrap();
        cube.data = vec![127; 4 * 4 * 4 * 6];
        cube.write(&mut std::fs::File::create(&path).unwrap())
            .unwrap();
        assert!(preview(&ctx, &path).err().unwrap().contains("cubemap"));
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[136..140].copy_from_slice(&0u32.to_le_bytes());
        bytes[28..32].copy_from_slice(&99u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&0x2100fu32.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        assert!(preview(&ctx, &path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn disconnected_worker_reports_failure_and_releases_controls() {
        let ctx = egui::Context::default();
        let mut app = Studio::default();
        app.states = vec![Status::Working];
        let (tx, rx) = mpsc::channel::<WorkerMessage>();
        app.receiver = Some(rx);
        drop(tx);
        app.poll(&ctx);
        assert!(app.receiver.is_none());
        assert!(matches!(app.states[0], Status::Failed(_)));
        assert!(app.notice.contains("unexpectedly"));
    }
    #[test]
    fn actual_dds_preview_decodes_color() {
        use image_dds::ddsfile::{D3D10ResourceDimension, Dds, DxgiFormat, NewDxgiParams};
        let mut dds = Dds::new_dxgi(NewDxgiParams {
            height: 2,
            width: 2,
            depth: None,
            format: DxgiFormat::R8G8B8A8_UNorm,
            mipmap_levels: Some(1),
            array_layers: None,
            caps2: None,
            is_cubemap: false,
            resource_dimension: D3D10ResourceDimension::Texture2D,
            alpha_mode: image_dds::ddsfile::AlphaMode::Straight,
        })
        .unwrap();
        dds.data = vec![255, 0, 0, 255].repeat(4);
        let img = image_dds::image_from_dds(&dds, 0).unwrap();
        assert_eq!(img.dimensions(), (2, 2));
        assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }
}
