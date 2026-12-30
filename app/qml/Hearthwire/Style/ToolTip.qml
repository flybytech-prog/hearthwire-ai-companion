import QtQuick
import QtQuick.Controls.Material as Material
import Hearthwire.Compat.Kirigami as Kirigami

// Material's tooltip is always dark, but its text takes the window's own text
// colour: too weak in any theme, dark on dark in a light one. This one is in
// the theme's tooltip colours, both of them, so it also follows a live switch.
Material.ToolTip {
    id: control

    Kirigami.Theme.inherit: false
    Kirigami.Theme.colorSet: Kirigami.Theme.Tooltip
    Material.Material.foreground: Kirigami.Theme.textColor

    background: Rectangle {
        implicitHeight: control.Material.Material.tooltipHeight
        color: control.Kirigami.Theme.backgroundColor
        border.color: control.Kirigami.Theme.disabledTextColor
        radius: 2
    }
}
