pragma Singleton
import QtQuick

// Colours and sizes: those of the icon, as on the page (style.css). They follow
// the light/dark preference of the desktop (or `mode`).
QtObject {
    id: theme

    // "system" | "light" | "dark"
    property string mode: "system"
    // Qt.styleHints.colorScheme / Qt.ColorScheme only exist from Qt 6.5 on
    // (Ubuntu 24.04 ships 6.4): without them, follow "system" as dark.
    readonly property bool systemLight: Qt.ColorScheme !== undefined
        && Qt.styleHints.colorScheme === Qt.ColorScheme.Light
    readonly property bool dark: mode === "dark" || (mode !== "light" && !systemLight)

    readonly property color bg:          dark ? "#0d211b" : "#fff9ee"
    readonly property color surface:     dark ? "#14302a" : "#ffffff"
    readonly property color surface2:    dark ? "#183029" : "#e8f0ec"
    readonly property color surface3:    dark ? "#214038" : "#d9e6e0"
    readonly property color textStrong:  dark ? "#fff7e8" : "#0c1d18"
    readonly property color text:        dark ? "#f0e9dc" : "#1f332c"
    readonly property color textMuted:   dark ? "#a3b8b0" : "#4c5f59"
    readonly property color textSubtle:  "#71717a"
    readonly property color accent:      dark ? "#1a7a63" : "#0f6b57"   // fills: 5:1 and more with white text
    readonly property color accentHover: dark ? "#156a56" : "#0c5646"
    readonly property color accentFg:    dark ? "#7fd8bd" : "#0b6350"   // accent text/borders
    readonly property color textOnAccent:    "#ffffff"
    readonly property color success:     dark ? "#4cc9a0" : "#0f7a5c"
    // The bowl of the icon: glaze, and broth for "somebody is in control".
    readonly property color glaze:       "#0f5c4c"
    readonly property color broth:       "#ffd166"
    readonly property color brothDeep:   "#f2bd45"
    readonly property color cream:       "#fff7e8"
    readonly property color chili:       "#d9483b"
    readonly property color ink:         "#14231f"
    readonly property color warning:     "#f59e0b"
    readonly property color danger:      "#c53a2e"
    readonly property color border:       line(0.10)
    readonly property color borderStrong: line(0.18)

    function line(a) { return dark ? Qt.rgba(0.82, 1, 0.92, a) : Qt.rgba(15 / 255, 92 / 255, 76 / 255, a * 1.6) }
    function accentA(a) { return Qt.rgba(52 / 255, 180 / 255, 145 / 255, a) }
    function brothA(a) { return Qt.rgba(1, 209 / 255, 102 / 255, a) }

    readonly property int radiusSm: 3
    readonly property int radius: 4
    readonly property int radiusLg: 4
}
