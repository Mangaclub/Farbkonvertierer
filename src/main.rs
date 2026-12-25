use anyhow::Result;

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None | Some("--gui") => farbkonvertierer::gui::run_gui(),
        Some(_) => farbkonvertierer::cli::run_from_env(),
    }
}
