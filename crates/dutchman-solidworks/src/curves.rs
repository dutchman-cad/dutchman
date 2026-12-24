//! Ellipses.
use serde_json::Value;

use crate::generate::meters;

/// The point where an ellipse's minor axis ends, `radius` from the center, a quarter turn from
/// the major axis that ends at `major`.
pub(crate) fn minor_end(
    center: (f64, f64),
    major: (f64, f64),
    radius: f64,
) -> Result<(f64, f64), String> {
    let (dx, dy) = (major.0 - center.0, major.1 - center.1);
    let length = dx.hypot(dy);
    if !(length > 0.0 && radius > 0.0) {
        return Err("an ellipse without two axes is not supported yet in SolidWorks output".into());
    }
    Ok((
        center.0 - dy / length * radius,
        center.1 + dx / length * radius,
    ))
}

/// A radius as the macro takes it.
pub(crate) fn radius(curve: &Value) -> Result<f64, String> {
    let radius = curve
        .get("r")
        .and_then(Value::as_f64)
        .ok_or("a sketch ellipse has no radius")?;
    meters(radius)?;
    Ok(radius)
}

/// Unverified: `ISketchManager::CreateEllipse` (center, major end, minor end).
pub(crate) const ELLIPSE_PRELUDE: &str = r#"
Private Function EllipseSeg(ByVal XC As Double, ByVal YC As Double, ByVal XA As Double, ByVal YA As Double, ByVal XB As Double, ByVal YB As Double, ByVal Construction As Boolean) As Object
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateEllipse(XC, YC, 0, XA, YA, 0, XB, YB, 0)
    Placed Seg, Construction
    Set EllipseSeg = Seg
End Function

Private Sub AddEllipse(ByVal XC As Double, ByVal YC As Double, ByVal XA As Double, ByVal YA As Double, ByVal XB As Double, ByVal YB As Double, ByVal Construction As Boolean)
    Dim Seg As Object
    Set Seg = EllipseSeg(XC, YC, XA, YA, XB, YB, Construction)
End Sub
"#;

pub(crate) const ELLIPSE_AT_PRELUDE: &str = r#"
Private Function EllipseSegAt(ByVal XC As Double, ByVal YC As Double, ByVal ZC As Double, ByVal X1 As Double, ByVal Y1 As Double, ByVal Z1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Z2 As Double, ByVal Construction As Boolean) As Object
    Dim CX As Double
    Dim CY As Double
    Dim AX As Double
    Dim AY As Double
    Dim BX As Double
    Dim BY_ As Double
    ToSketch XC, YC, ZC, CX, CY
    ToSketch X1, Y1, Z1, AX, AY
    ToSketch X2, Y2, Z2, BX, BY_
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateEllipse(CX, CY, 0, AX, AY, 0, BX, BY_, 0)
    Placed Seg, Construction
    Set EllipseSegAt = Seg
End Function

Private Sub AddEllipseAt(ByVal XC As Double, ByVal YC As Double, ByVal ZC As Double, ByVal X1 As Double, ByVal Y1 As Double, ByVal Z1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Z2 As Double, ByVal Construction As Boolean)
    Dim Seg As Object
    Set Seg = EllipseSegAt(XC, YC, ZC, X1, Y1, Z1, X2, Y2, Z2, Construction)
End Sub
"#;
