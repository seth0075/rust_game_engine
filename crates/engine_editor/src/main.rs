mod project;
mod scene;
mod viewport;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "Game Engine Editor",
        options,
        Box::new(|context| Ok(Box::new(project::Editor::new(context)?))),
    )
}
