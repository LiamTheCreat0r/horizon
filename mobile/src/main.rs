//! The mobile launcher in a phone-sized window on a computer, to work on its screens. It signs in
//! and downloads for real; Play prints the command line the phone would start the game with.
//!
//!     cargo run --bin horizon-mobile-preview -- DATA_FOLDER

#[cfg(any(target_os = "ios", target_os = "android"))]
fn main() {}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn main() -> eframe::Result {
    use horizon_mobile::{files::Folders, i18n, launcher::Launcher, ui, Platform};

    struct Computer;
    impl Platform for Computer {
        fn open_url(&self, url: &str) -> Result<(), String> {
            println!("open {url}");
            Ok(())
        }
        fn start_game(&self, args: &[String]) -> Result<(), String> {
            println!("start {args:?}");
            Ok(())
        }
    }
    struct App(Launcher);
    impl eframe::App for App {
        fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
            ui::show(ui, &self.0, egui::Margin::ZERO);
        }
    }

    let Some(data) = std::env::args_os().nth(1).map(std::path::PathBuf::from) else {
        eprintln!("usage: horizon-mobile-preview DATA_FOLDER");
        std::process::exit(2);
    };
    i18n::set_locale(&sys_locale::get_locale().unwrap_or_default());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([390.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Horizon mobile",
        options,
        Box::new(|cc| {
            ui::setup(&cc.egui_ctx);
            let ctx = cc.egui_ctx.clone();
            let folders = Folders {
                shared: data.join("shared"),
                data,
            };
            Ok(Box::new(App(Launcher::new(
                folders,
                Box::new(Computer),
                Box::new(move || ctx.request_repaint()),
            ))))
        }),
    )
}
