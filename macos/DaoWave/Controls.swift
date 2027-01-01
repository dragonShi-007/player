import SwiftUI

// Pointer feedback stays inside each control. Hovering never publishes a player
// change or alters the surrounding layout, including in the compact sidebar.
struct DaoButtonStyle: ButtonStyle {
    enum Kind { case primary, secondary, tool, play, row, record }
    let kind: Kind
    let selected: Bool

    init(_ kind:Kind,selected:Bool = false) {
        self.kind = kind
        self.selected = selected
    }

    func makeBody(configuration:Configuration) -> some View {
        Surface(configuration:configuration,kind:kind,selected:selected)
    }

    private struct Surface: View {
        let configuration: ButtonStyleConfiguration
        let kind: Kind
        let selected: Bool
        @Environment(\.isEnabled) private var enabled
        @Environment(\.controlSize) private var size
        @Environment(\.accessibilityReduceMotion) private var reduceMotion
        @State private var hovering = false

        private var hot: Bool { enabled && hovering }
        private var pressed: Bool { enabled && configuration.isPressed }
        private var compact: Bool { size == .small || size == .mini }
        private var solid: Bool { kind == .primary || kind == .play || kind == .record }
        private var action: Bool { kind == .primary || kind == .secondary || kind == .record }
        private var height: CGFloat {
            switch kind {
            case .row: return 0
            case .play: return compact ? 36 : 46
            case .tool: return compact ? 26 : 32
            default: return compact ? 28 : 35
            }
        }

        private var fill: Color {
            if kind == .record { return Color(red:0.86,green:0.19,blue:0.24) }
            if solid { return mint }
            if selected { return mint.opacity(hot ? 0.20 : 0.13) }
            if pressed { return Color.white.opacity(0.16) }
            if hot { return Color.white.opacity(0.105) }
            return kind == .secondary ? Color.white.opacity(0.065) : .clear
        }

        private var rim: Color {
            if selected { return mint.opacity(hot ? 0.36 : 0.18) }
            if solid { return Color.white.opacity(0.26) }
            if kind == .secondary { return Color.white.opacity(hot ? 0.25 : 0.12) }
            return .clear
        }

        var body: some View {
            let shape = RoundedRectangle(cornerRadius:kind == .play ? height/2 : (compact ? 8 : 10),style:.continuous)
            let padding:CGFloat = action ? (compact ? 10 : 14) : 0
            let square = kind == .tool || kind == .play
            let animation:Animation? = reduceMotion ? nil : .easeOut(duration:pressed ? 0.065 : 0.14)
            return configuration.label
                .padding(.horizontal,padding)
                .frame(minWidth:square ? height : 0,minHeight:height)
                .foregroundColor(kind == .record ? .white : solid ? ink : selected ? mint : .primary)
                .background(shape.fill(fill))
                .overlay(shape.strokeBorder(rim,lineWidth:1).allowsHitTesting(false))
                .contentShape(shape)
                .brightness(pressed ? -0.09 : (hot && solid ? 0.08 : 0))
                .scaleEffect(pressed && !reduceMotion && kind != .row ? 0.96 : 1)
                .opacity(enabled ? 1 : 0.42)
                .animation(animation,value:selected)
                .animation(animation,value:hot)
                .animation(animation,value:pressed)
                .onHover { hovering = $0 }
        }
    }
}
