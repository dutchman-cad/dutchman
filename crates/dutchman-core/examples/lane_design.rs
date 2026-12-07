use dutchman_core::{ir_wire, Format, Report};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = std::env::args().nth(1).ok_or("supply a FreeCAD path")?;
    let model = dutchman_core::read(
        Format::FreeCadDocument,
        std::path::Path::new(&input),
        &mut Report::default(),
    )?;
    println!(
        "{}",
        serde_json::to_string_pretty(&ir_wire::to_value(&model.ir)?)?
    );
    Ok(())
}
