import QtQuick
import QtQuick.Controls.Material as Material
import Hearthwire.Compat.Kirigami as Kirigami

// An unchecked radio button's outline, and why there is no `when`: see
// CheckBox.qml.
Material.RadioButton {
    id: control

    Binding {
        target: control.indicator.border
        property: "color"
        value: !control.enabled ? control.Material.Material.hintTextColor
            : control.checked || control.down ? control.Material.Material.accentColor
            : control.Kirigami.Theme.textColor
    }
}
