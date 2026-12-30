import QtQuick
import QtQuick.Controls.Material as Material
import Hearthwire.Compat.Kirigami as Kirigami

// An unchecked box has the outline of the theme's text colour, which reads on
// every theme's background; Material's grey knows only black and white ones.
// The other states are Material's own (its CheckIndicator.qml), named here: a
// Binding with `when` would hand the colour back while Material still animates
// it, and the outline could stay in the wrong one.
Material.CheckBox {
    id: control

    Binding {
        target: control.indicator.border
        property: "color"
        value: !control.enabled ? control.Material.Material.hintTextColor
            : control.checkState !== Qt.Unchecked ? control.Material.Material.accentColor
            : control.Kirigami.Theme.textColor
    }
}
