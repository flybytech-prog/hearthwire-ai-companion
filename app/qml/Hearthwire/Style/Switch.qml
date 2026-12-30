import QtQuick
import QtQuick.Controls.Material as Material
import Hearthwire.Compat.Kirigami as Kirigami

// A switch that is off: outline and handle in the theme's text colour, on the
// window's own background; under the pointer the track fills a little. The
// other states are Material's own (its SwitchIndicator.qml); why they are
// named here: see CheckBox.qml.
Material.Switch {
    id: control

    Binding {
        target: control.indicator.border
        property: "color"
        value: control.enabled
            ? (control.checked ? control.Material.Material.switchCheckedTrackColor : control.Kirigami.Theme.textColor)
            : (control.checked ? control.Material.Material.switchDisabledCheckedTrackColor
                               : control.Material.Material.switchDisabledUncheckedTrackBorderColor)
    }
    Binding {
        target: control.indicator.handle
        property: "color"
        value: control.enabled
            ? (control.checked ? control.Material.Material.switchCheckedHandleColor : control.Kirigami.Theme.textColor)
            : (control.checked ? control.Material.Material.switchDisabledCheckedHandleColor
                               : control.Material.Material.switchDisabledUncheckedHandleColor)
    }
    Binding {
        target: control.indicator
        property: "color"
        value: control.enabled
            ? (control.checked ? control.Material.Material.switchCheckedTrackColor
                               : Qt.alpha(control.Kirigami.Theme.textColor, control.hovered ? 0.15 : 0))
            : (control.checked ? control.Material.Material.switchDisabledCheckedTrackColor
                               : control.Material.Material.switchDisabledUncheckedTrackColor)
    }
}
