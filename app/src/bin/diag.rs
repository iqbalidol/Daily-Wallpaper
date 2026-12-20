//! Bisect: minimal wgpu eframe window with per-frame log to a file.
use eframe::egui;
use std::io::Write;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([940.0, 680.0])
            .with_title("bisect-window"),
        ..Default::default()
    };
    eframe::run_native("bisect", options, Box::new(|_cc| {
        Ok(Box::new(B { n: 0 }))
    }))
}

struct B { n: u32 }
impl eframe::App for B {
    fn update(&mut self, ctx: &egui::Context, _f: &mut eframe::Frame) {
        self.n += 1;
        ctx.request_repaint();
        // stay alive; report screen/inner once
        if self.n == 30 {
            let r = ctx.screen_rect();
            let inner = ctx.input(|i| i.viewport().inner_rect);
            let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
            let dir = base + "\\DailyDesktop";
            let _ = std::fs::create_dir_all(&dir);
            let p = dir + "\\bisect.txt";
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
                let _ = writeln!(f, "n={} screen={}x{} inner={:?}", self.n, r.width() as i32, r.height() as i32, inner.map(|x|(x.width() as i32,x.height() as i32)));
            }
        }
    }
}
