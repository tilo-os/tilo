app so.tilo.template.native "Shapes" (icon: .circle, category: .utility, native: "native")

// A tilolang package that carries a native part of its own (`native: "native"` above).
//
// The types, their actions and the window are tilolang, as in every Tilo app: the system stores,
// syncs and versions the shape, and every change is one of its actions, with history, undo and
// permissions. The program in `native/` is the part tilolang leaves to native code: it draws the
// shape on the GPU itself, in a window of its own, and follows the shape as anyone changes it. It
// holds nothing of its own: a press on its surface runs `change_colour` below, as the button here
// does. `tilolang build` compiles it for this machine and carries it in the package; a device
// runs it only once the person allowed it.

/// A shape whose colour the package's native part draws.
type Shape {
    /// Where the shape's colour sits on the colour wheel, in degrees.
    hue: Int
}

root Shape

default view shape for Shape

/// Turn the shape's colour a step further around the wheel.
primary action change_colour(s: Shape) (icon: .palette, did: "changed the colour") {
    s.hue = (s.hue + 67) % 360
}

/// The shape's window: its colour, and the button that changes it. The native part draws the
/// shape itself.
view shape(s: Shape) {
    std.page(s) {
        ui.Text("Shapes", role: .title) as title
        ui.Text("Hue {s.hue}°") as hue
        button(label: "Change colour", on: change_colour(s)) as change_colour_button
    }
}

/// A shape that changed colour twice.
scenario "turned twice" {
    let s = root Shape
    s.hue = 134
}
