import CoreGraphics
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public extension Color {
    init(rgba: RgbaColorDTO) {
        self.init(
            red: Double(rgba.r),
            green: Double(rgba.g),
            blue: Double(rgba.b),
            opacity: Double(rgba.a)
        )
    }
}

/// Canonical `v4.css` palette & layout constants sourced directly from Rust `os_app_theme_tokens_json`.
public struct ResolvedThemePalette: Equatable, Sendable {
    /// Used when the Rust theme is unavailable or the HUD has no editor palette.
    static let brandGreen = Color(hex: "#009c65")
    private static let brandHover = Color(hex: "#27aa76")
    var clipHighlight: Color { Color(hex: isDark ? "#69c998" : "#73e0a9") }

    public let isDark: Bool
    public let bg: Color
    public let bgGlow: Color
    public let surface: Color
    public let surface1: Color
    public let surface2: Color
    public let surface3: Color
    public let surfaceHi: Color
    public let border: Color
    public let borderSoft: Color
    public let borderHi: Color
    public let shellRule: Color
    public let shellRuleSoft: Color
    public let fg: Color
    public let fg2: Color
    public let fgEmphasis: Color
    public let muted: Color
    public let meta: Color
    public let brand: Color
    public let brandLo: Color
    public let accentOn: Color
    public let accentSoft: Color
    public let accentBorder: Color
    public let playhead: Color
    public let zoom: Color
    public let annotation: Color
    public let speed: Color
    public let danger: Color
    public let dangerSoft: Color
    public let warn: Color
    public let warnSoft: Color
    public let audioPill: Color
    public let layoutPill: Color
    public let aiViolet: Color
    public let topbarH: CGFloat
    public let railW: CGFloat
    public let inspectorW: CGFloat
    public let chatW: CGFloat
    public let bottomH: CGFloat

    private struct ThemeSemanticPillExtrasDTO: Decodable {
        let audioPill: RgbaColorDTO?
        let layoutPill: RgbaColorDTO?
        let aiViolet: RgbaColorDTO?
    }

    public static func loadFromRust(darkMode: Bool) -> ResolvedThemePalette {
        if let rawJSON = try? OpenScreenAppServices.themeTokensJSON(darkMode: darkMode),
           let data = rawJSON.data(using: .utf8),
           let dto = try? JSONDecoder().decode(ThemeTokensDTO.self, from: data) {
            let extras = try? JSONDecoder().decode(ThemeSemanticPillExtrasDTO.self, from: data)
            return ResolvedThemePalette(dto: dto, pillExtras: extras)
        }
        if let dto = try? OpenScreenAppServices.themeTokens(darkMode: darkMode) {
            return ResolvedThemePalette(dto: dto)
        }
        return darkMode ? .fallbackDark : .fallbackLight
    }

    public init(dto: ThemeTokensDTO) {
        self.init(dto: dto, pillExtras: nil)
    }

    private init(dto: ThemeTokensDTO, pillExtras: ThemeSemanticPillExtrasDTO?) {
        let dark = dto.mode == "dark"
        self.isDark = dark
        self.bg = Color(rgba: dto.bg)
        self.bgGlow = Color(rgba: dto.bgGlow)
        self.surface = Color(rgba: dto.surface)
        self.surface1 = Color(rgba: dto.surface1)
        self.surface2 = Color(rgba: dto.surface2)
        self.surface3 = Color(rgba: dto.surface3)
        self.surfaceHi = Color(rgba: dto.surfaceHi)
        self.border = Color(rgba: dto.border)
        self.borderSoft = Color(rgba: dto.borderSoft)
        self.borderHi = Color(rgba: dto.borderHi)
        self.shellRule = Color(rgba: dto.shellRule)
        self.shellRuleSoft = Color(rgba: dto.shellRuleSoft)
        self.fg = Color(rgba: dto.fg)
        self.fg2 = Color(rgba: dto.fg2)
        self.fgEmphasis = Color(rgba: dto.fgEmphasis)
        self.muted = Color(rgba: dto.muted)
        self.meta = Color(rgba: dto.meta)
        self.brand = Color(rgba: dto.brand)
        self.brandLo = Color(rgba: dto.brandLo)
        self.accentOn = Color(rgba: dto.accentOn)
        self.accentSoft = Color(rgba: dto.accentSoft)
        self.accentBorder = Color(rgba: dto.accentBorder)
        self.playhead = Color(rgba: dto.playhead)
        self.zoom = Color(rgba: dto.zoom)
        self.annotation = Color(rgba: dto.annotation)
        self.speed = Color(rgba: dto.speed)
        self.danger = Color(rgba: dto.danger)
        self.dangerSoft = Color(rgba: dto.dangerSoft)
        self.warn = Color(rgba: dto.warn)
        self.warnSoft = Color(rgba: dto.warnSoft)
        self.audioPill = pillExtras?.audioPill.map { Color(rgba: $0) }
            ?? (dark
                ? Color(red: 0xf4 / 255.0, green: 0x72 / 255.0, blue: 0xb6 / 255.0)
                : Color(red: 0xec / 255.0, green: 0x48 / 255.0, blue: 0x99 / 255.0))
        self.layoutPill = pillExtras?.layoutPill.map { Color(rgba: $0) }
            ?? (dark
                ? Color(red: 0xa8 / 255.0, green: 0x55 / 255.0, blue: 0xf7 / 255.0)
                : Color(red: 0x93 / 255.0, green: 0x33 / 255.0, blue: 0xea / 255.0))
        self.aiViolet = pillExtras?.aiViolet.map { Color(rgba: $0) }
            ?? (dark
                ? Color(red: 0x93 / 255.0, green: 0x61 / 255.0, blue: 0xe3 / 255.0)
                : Color(red: 0x7c / 255.0, green: 0x3a / 255.0, blue: 0xed / 255.0))
        self.topbarH = CGFloat(dto.topbarH)
        self.railW = CGFloat(dto.railW)
        self.inspectorW = CGFloat(dto.inspectorW)
        self.chatW = CGFloat(dto.chatW)
        self.bottomH = CGFloat(dto.bottomH)
    }

    private static let fallbackDark = ResolvedThemePalette(
        isDark: true,
        bg: Color(hex: "#0a0d12"),
        bgGlow: Color(hex: "#13171f"),
        surface: Color(hex: "#14181f"),
        surface1: Color(hex: "#191d26"),
        surface2: Color(hex: "#1c2029"),
        surface3: Color(hex: "#252a35"),
        surfaceHi: Color(hex: "#2b313b"),
        border: Color(hex: "#252a35"),
        borderSoft: Color(hex: "#1c2029"),
        borderHi: Color(hex: "#3a4150"),
        shellRule: Color(hex: "#252a35"),
        shellRuleSoft: Color(hex: "#1c2029"),
        fg: Color(hex: "#e6e9ef"),
        fg2: Color(hex: "#f3f5f8"),
        fgEmphasis: .white,
        muted: Color(hex: "#8b95a3"),
        meta: Color(hex: "#7a8491"),
        brand: brandGreen,
        brandLo: brandHover,
        accentOn: Color(hex: "#0a0d12"),
        accentSoft: brandGreen.opacity(0.14),
        accentBorder: brandGreen.opacity(0.30),
        playhead: Color(hex: "#6c55ff"),
        zoom: Color(hex: "#3b82f6"),
        annotation: Color(hex: "#fbbf24"),
        speed: Color(hex: "#fb923c"),
        danger: Color(hex: "#f87171"),
        dangerSoft: Color(hex: "#f87171").opacity(0.16),
        warn: Color(hex: "#fbbf24"),
        warnSoft: Color(hex: "#fbbf24").opacity(0.16),
        audioPill: Color(hex: "#f472b6"),
        layoutPill: Color(hex: "#a855f7"),
        aiViolet: Color(hex: "#9361e3"),
        topbarH: 58,
        railW: 52,
        inspectorW: 316,
        chatW: 392,
        bottomH: 392
    )

    private static let fallbackLight = ResolvedThemePalette(
        isDark: false,
        bg: Color(hex: "#eaeef3"),
        bgGlow: .white,
        surface: .white,
        surface1: Color(hex: "#f1f5f9"),
        surface2: Color(hex: "#e2e8f0"),
        surface3: Color(hex: "#cbd5e1"),
        surfaceHi: .white,
        border: Color(hex: "#e2e8f0"),
        borderSoft: Color(hex: "#e6eaef"),
        borderHi: Color(hex: "#cbd5e1"),
        shellRule: Color(hex: "#cbd5e1"),
        shellRuleSoft: Color(hex: "#d3dbe4"),
        fg: Color(hex: "#0f172a"),
        fg2: Color(hex: "#334155"),
        fgEmphasis: Color(hex: "#020617"),
        muted: Color(hex: "#64748b"),
        meta: Color(hex: "#6b7a90"),
        brand: brandGreen,
        brandLo: brandHover,
        accentOn: Color(hex: "#0a0d12"),
        accentSoft: brandGreen.opacity(0.12),
        accentBorder: brandGreen.opacity(0.28),
        playhead: Color(hex: "#6c55ff"),
        zoom: Color(hex: "#3b82f6"),
        annotation: Color(hex: "#eab308"),
        speed: Color(hex: "#f97316"),
        danger: Color(hex: "#ef4444"),
        dangerSoft: Color(hex: "#ef4444").opacity(0.12),
        warn: Color(hex: "#f59e0b"),
        warnSoft: Color(hex: "#f59e0b").opacity(0.14),
        audioPill: Color(hex: "#ec4899"),
        layoutPill: Color(hex: "#9333ea"),
        aiViolet: Color(hex: "#7c3aed"),
        topbarH: 58,
        railW: 52,
        inspectorW: 316,
        chatW: 392,
        bottomH: 392
    )

    public init(
        isDark: Bool, bg: Color, bgGlow: Color, surface: Color, surface1: Color, surface2: Color,
        surface3: Color, surfaceHi: Color, border: Color, borderSoft: Color, borderHi: Color,
        shellRule: Color, shellRuleSoft: Color, fg: Color, fg2: Color, fgEmphasis: Color,
        muted: Color, meta: Color, brand: Color, brandLo: Color, accentOn: Color,
        accentSoft: Color, accentBorder: Color, playhead: Color, zoom: Color, annotation: Color,
        speed: Color, danger: Color, dangerSoft: Color, warn: Color, warnSoft: Color,
        audioPill: Color, layoutPill: Color, aiViolet: Color? = nil, topbarH: CGFloat, railW: CGFloat, inspectorW: CGFloat,
        chatW: CGFloat, bottomH: CGFloat
    ) {
        self.isDark = isDark
        self.bg = bg
        self.bgGlow = bgGlow
        self.surface = surface
        self.surface1 = surface1
        self.surface2 = surface2
        self.surface3 = surface3
        self.surfaceHi = surfaceHi
        self.border = border
        self.borderSoft = borderSoft
        self.borderHi = borderHi
        self.shellRule = shellRule
        self.shellRuleSoft = shellRuleSoft
        self.fg = fg
        self.fg2 = fg2
        self.fgEmphasis = fgEmphasis
        self.muted = muted
        self.meta = meta
        self.brand = brand
        self.brandLo = brandLo
        self.accentOn = accentOn
        self.accentSoft = accentSoft
        self.accentBorder = accentBorder
        self.playhead = playhead
        self.zoom = zoom
        self.annotation = annotation
        self.speed = speed
        self.danger = danger
        self.dangerSoft = dangerSoft
        self.warn = warn
        self.warnSoft = warnSoft
        self.audioPill = audioPill
        self.layoutPill = layoutPill
        self.aiViolet = aiViolet ?? (isDark ? Color(hex: "#9361e3") : Color(hex: "#7c3aed"))
        self.topbarH = topbarH
        self.railW = railW
        self.inspectorW = inspectorW
        self.chatW = chatW
        self.bottomH = bottomH
    }
}

/// Thread-safe cache for Rust `os_app_design_profile_json("macos", ...)` across the 8 possible
/// `(darkMode, reduceTransparency, highContrast)` combinations (zero per-frame FFI/JSON churn).
public final class OpenScreenDesignProfileCache: @unchecked Sendable {
    public static let shared = OpenScreenDesignProfileCache()

    private struct CacheKey: Hashable {
        let darkMode: Bool
        let reduceTransparency: Bool
        let highContrast: Bool
    }

    private let lock = NSLock()
    private var cache: [CacheKey: DesignProfileDTO] = [:]

    private init() {}

    public func resolve(
        darkMode: Bool,
        reduceTransparency: Bool = false,
        highContrast: Bool = false
    ) -> DesignProfileDTO {
        let key = CacheKey(
            darkMode: darkMode,
            reduceTransparency: reduceTransparency,
            highContrast: highContrast
        )
        lock.lock()
        if let hit = cache[key] {
            lock.unlock()
            return hit
        }
        lock.unlock()

        let resolved: DesignProfileDTO
        if let fromRust = try? OpenScreenAppServices.designProfile(
            platform: "macos",
            darkMode: darkMode,
            reduceTransparency: reduceTransparency,
            highContrast: highContrast
        ) {
            resolved = fromRust
        } else {
            resolved = DesignProfileDTO.macosFallback(
                darkMode: darkMode,
                reduceTransparency: reduceTransparency,
                highContrast: highContrast
            )
        }

        lock.lock()
        cache[key] = resolved
        lock.unlock()
        return resolved
    }
}

// MARK: - Canonical Lucide Vector Icon Renderer (`os_app_lucide_icon_shapes_json`)

private final class LucideShapeCache: @unchecked Sendable {
    static let shared = LucideShapeCache()
    private let lock = NSLock()
    private var shapeCache: [String: [LucideSvgShapeDTO]] = [:]
    private var pathCache: [String: [CGPath]] = [:]
    private var missCount: Int = 0

    var cachedIconCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return pathCache.count
    }

    var buildMissCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return missCount
    }

    func shapes(for name: String) -> [LucideSvgShapeDTO]? {
        lock.lock()
        if let existing = shapeCache[name] {
            lock.unlock()
            return existing
        }
        lock.unlock()

        guard let loaded = try? OpenScreenAppServices.lucideIconShapes(name: name) else {
            return nil
        }
        lock.lock()
        shapeCache[name] = loaded
        lock.unlock()
        return loaded
    }

    func paths(for name: String) -> [CGPath]? {
        lock.lock()
        if let existing = pathCache[name] {
            lock.unlock()
            return existing
        }
        lock.unlock()

        guard let shapes = shapes(for: name), !shapes.isEmpty else {
            return nil
        }
        let built: [CGPath] = shapes.map { Self.buildPath(for: $0).cgPath }
        lock.lock()
        if let raced = pathCache[name] {
            lock.unlock()
            return raced
        }
        pathCache[name] = built
        missCount += 1
        lock.unlock()
        return built
    }

    private static func buildPath(for shape: LucideSvgShapeDTO) -> Path {
        switch shape {
        case let .path(d):
            return SVGPathParser.parse(d)
        case let .circle(cx, cy, r):
            return Path(ellipseIn: CGRect(x: CGFloat(cx - r), y: CGFloat(cy - r), width: CGFloat(r * 2), height: CGFloat(r * 2)))
        case let .rect(x, y, width, height, rx):
            let rect = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width), height: CGFloat(height))
            return rx > 0 ? Path(roundedRect: rect, cornerRadius: CGFloat(rx)) : Path(rect)
        case let .line(x1, y1, x2, y2):
            var p = Path()
            p.move(to: CGPoint(x: CGFloat(x1), y: CGFloat(y1)))
            p.addLine(to: CGPoint(x: CGFloat(x2), y: CGFloat(y2)))
            return p
        case let .polyline(pts):
            var p = Path()
            for (idx, pt) in pts.enumerated() where pt.count >= 2 {
                let cg = CGPoint(x: CGFloat(pt[0]), y: CGFloat(pt[1]))
                if idx == 0 { p.move(to: cg) } else { p.addLine(to: cg) }
            }
            return p
        case let .polygon(pts):
            var p = Path()
            for (idx, pt) in pts.enumerated() where pt.count >= 2 {
                let cg = CGPoint(x: CGFloat(pt[0]), y: CGFloat(pt[1]))
                if idx == 0 { p.move(to: cg) } else { p.addLine(to: cg) }
            }
            p.closeSubpath()
            return p
        }
    }
}

/// Renders exact 24x24 Lucide vector icons from `openscreen-app` (`os_app_lucide_icon_shapes_json`),
/// using a static parsed `CGPath` cache so SwiftUI never re-parses SVG strings on redraw,
/// falling back cleanly to SF Symbols if an icon name is unavailable.
public struct LucideIconView: View {
    public let name: String
    public let size: CGFloat
    public let strokeWidth: CGFloat
    public let fallbackSymbol: String

    /// Pre-parsed static icon path lookup (exposed for deterministic perf regression tests).
    public static func cachedPaths(for name: String) -> [CGPath]? {
        LucideShapeCache.shared.paths(for: name)
    }

    public static var cachedIconCount: Int {
        LucideShapeCache.shared.cachedIconCount
    }

    public static var iconCacheBuildCount: Int {
        LucideShapeCache.shared.buildMissCount
    }

    public init(_ name: String, size: CGFloat = 16, strokeWidth: CGFloat = 2.0, fallback: String = "square") {
        self.name = name
        self.size = size
        self.strokeWidth = strokeWidth
        self.fallbackSymbol = fallback
    }

    public var body: some View {
        if let cachedPaths = LucideShapeCache.shared.paths(for: name), !cachedPaths.isEmpty {
            Canvas { context, canvasSize in
                let sx = canvasSize.width / 24.0
                let sy = canvasSize.height / 24.0
                let scale = min(sx, sy)
                let style = StrokeStyle(lineWidth: strokeWidth * scale, lineCap: .round, lineJoin: .round)
                let transform = CGAffineTransform(scaleX: scale, y: scale)

                for cgPath in cachedPaths {
                    let path = Path(cgPath).applying(transform)
                    context.stroke(path, with: .foreground, style: style)
                }
            }
            .frame(width: size, height: size)
        } else {
            Image(systemName: fallbackSymbol)
                .font(.system(size: size * 0.85, weight: .medium))
                .frame(width: size, height: size)
        }
    }
}

private final class SVGPathParseCache: @unchecked Sendable {
    static let shared = SVGPathParseCache()
    private let lock = NSLock()
    private var cache: [String: CGPath] = [:]
    private var missCount: Int = 0

    var count: Int {
        lock.lock()
        defer { lock.unlock() }
        return cache.count
    }

    var parseCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return missCount
    }

    func lookup(_ d: String) -> CGPath? {
        lock.lock()
        defer { lock.unlock() }
        return cache[d]
    }

    func store(_ d: String, cgPath: CGPath) -> CGPath {
        lock.lock()
        defer { lock.unlock() }
        if let existing = cache[d] {
            return existing
        }
        cache[d] = cgPath
        missCount += 1
        return cgPath
    }
}

/// Minimal SVG path `d` parser supporting Lucide commands (`M/m/L/l/H/h/V/v/C/c/S/s/Q/q/A/a/Z/z`),
/// backed by a thread-safe static parsed `CGPath` cache.
public enum SVGPathParser {
    public static var cachedPathCount: Int {
        SVGPathParseCache.shared.count
    }

    public static var parseMissCount: Int {
        SVGPathParseCache.shared.parseCount
    }

    public static func parse(_ d: String) -> Path {
        if let cached = SVGPathParseCache.shared.lookup(d) {
            return Path(cached)
        }
        let parsed = parseUncached(d)
        let stored = SVGPathParseCache.shared.store(d, cgPath: parsed.cgPath)
        return Path(stored)
    }

    private static func parseUncached(_ d: String) -> Path {
        var path = Path()
        let chars = Array(d.unicodeScalars)
        var i = 0
        var cmd: Character = "M"
        var cur = CGPoint.zero
        var startPt = CGPoint.zero
        var lastCtrl: CGPoint?

        func skipSep() {
            while i < chars.count {
                let v = chars[i].value
                if v == 32 || v == 9 || v == 10 || v == 13 || v == 44 { i += 1 } else { break }
            }
        }

        func hasNumber() -> Bool {
            skipSep()
            guard i < chars.count else { return false }
            let ch = chars[i]
            return (ch >= "0" && ch <= "9") || ch == "-" || ch == "+" || ch == "."
        }

        func readNumber() -> CGFloat {
            skipSep()
            let start = i
            if i < chars.count && (chars[i] == "-" || chars[i] == "+") { i += 1 }
            var sawDot = false
            while i < chars.count {
                let ch = chars[i]
                if ch >= "0" && ch <= "9" {
                    i += 1
                } else if ch == "." && !sawDot {
                    sawDot = true
                    i += 1
                } else {
                    break
                }
            }
            if i < chars.count && (chars[i] == "e" || chars[i] == "E") {
                i += 1
                if i < chars.count && (chars[i] == "-" || chars[i] == "+") { i += 1 }
                while i < chars.count && chars[i] >= "0" && chars[i] <= "9" { i += 1 }
            }
            let str = String(String.UnicodeScalarView(chars[start..<i]))
            return CGFloat(Double(str) ?? 0)
        }

        func readFlag() -> Bool {
            skipSep()
            guard i < chars.count else { return false }
            let val = chars[i] == "1"
            i += 1
            return val
        }

        while i < chars.count {
            skipSep()
            guard i < chars.count else { break }
            let ch = Character(chars[i])
            if ch.isLetter {
                cmd = ch
                i += 1
            }

            switch cmd {
            case "M", "m":
                let rel = (cmd == "m")
                var first = true
                while hasNumber() {
                    let x = readNumber()
                    let y = readNumber()
                    let pt = rel ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                    if first {
                        path.move(to: pt)
                        startPt = pt
                        first = false
                    } else {
                        path.addLine(to: pt)
                    }
                    cur = pt
                    lastCtrl = nil
                }
            case "L", "l":
                let rel = (cmd == "l")
                while hasNumber() {
                    let x = readNumber()
                    let y = readNumber()
                    let pt = rel ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                    path.addLine(to: pt)
                    cur = pt
                    lastCtrl = nil
                }
            case "H", "h":
                let rel = (cmd == "h")
                while hasNumber() {
                    let x = readNumber()
                    let pt = CGPoint(x: rel ? cur.x + x : x, y: cur.y)
                    path.addLine(to: pt)
                    cur = pt
                    lastCtrl = nil
                }
            case "V", "v":
                let rel = (cmd == "v")
                while hasNumber() {
                    let y = readNumber()
                    let pt = CGPoint(x: cur.x, y: rel ? cur.y + y : y)
                    path.addLine(to: pt)
                    cur = pt
                    lastCtrl = nil
                }
            case "C", "c":
                let rel = (cmd == "c")
                while hasNumber() {
                    let x1 = readNumber(), y1 = readNumber()
                    let x2 = readNumber(), y2 = readNumber()
                    let x = readNumber(), y = readNumber()
                    let c1 = rel ? CGPoint(x: cur.x + x1, y: cur.y + y1) : CGPoint(x: x1, y: y1)
                    let c2 = rel ? CGPoint(x: cur.x + x2, y: cur.y + y2) : CGPoint(x: x2, y: y2)
                    let pt = rel ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                    path.addCurve(to: pt, control1: c1, control2: c2)
                    cur = pt
                    lastCtrl = c2
                }
            case "S", "s":
                let rel = (cmd == "s")
                while hasNumber() {
                    let x2 = readNumber(), y2 = readNumber()
                    let x = readNumber(), y = readNumber()
                    let c1: CGPoint
                    if let lc = lastCtrl {
                        c1 = CGPoint(x: 2 * cur.x - lc.x, y: 2 * cur.y - lc.y)
                    } else {
                        c1 = cur
                    }
                    let c2 = rel ? CGPoint(x: cur.x + x2, y: cur.y + y2) : CGPoint(x: x2, y: y2)
                    let pt = rel ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                    path.addCurve(to: pt, control1: c1, control2: c2)
                    cur = pt
                    lastCtrl = c2
                }
            case "Q", "q":
                let rel = (cmd == "q")
                while hasNumber() {
                    let x1 = readNumber(), y1 = readNumber()
                    let x = readNumber(), y = readNumber()
                    let c1 = rel ? CGPoint(x: cur.x + x1, y: cur.y + y1) : CGPoint(x: x1, y: y1)
                    let pt = rel ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                    path.addQuadCurve(to: pt, control: c1)
                    cur = pt
                    lastCtrl = c1
                }
            case "A", "a":
                let rel = (cmd == "a")
                while hasNumber() {
                    let rx = abs(readNumber())
                    let ry = abs(readNumber())
                    let rot = readNumber()
                    let largeArc = readFlag()
                    let sweep = readFlag()
                    let x = readNumber()
                    let y = readNumber()
                    let target = rel ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                    addSvgArc(to: &path, from: cur, to: target, rx: rx, ry: ry, xAxisRotationDeg: rot, largeArc: largeArc, sweep: sweep)
                    cur = target
                    lastCtrl = nil
                }
            case "Z", "z":
                path.closeSubpath()
                cur = startPt
                lastCtrl = nil
            default:
                i += 1
            }
        }
        return path
    }

    private static func addSvgArc(
        to path: inout Path,
        from p1: CGPoint,
        to p2: CGPoint,
        rx rxIn: CGFloat,
        ry ryIn: CGFloat,
        xAxisRotationDeg: CGFloat,
        largeArc: Bool,
        sweep: Bool
    ) {
        if rxIn < 1e-4 || ryIn < 1e-4 || hypot(p2.x - p1.x, p2.y - p1.y) < 1e-4 {
            path.addLine(to: p2)
            return
        }
        let phi = xAxisRotationDeg * .pi / 180.0
        let cosPhi = cos(phi)
        let sinPhi = sin(phi)
        let dx2 = (p1.x - p2.x) * 0.5
        let dy2 = (p1.y - p2.y) * 0.5
        let x1p = cosPhi * dx2 + sinPhi * dy2
        let y1p = -sinPhi * dx2 + cosPhi * dy2

        var rx = rxIn
        var ry = ryIn
        let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
        if lambda > 1.0 {
            let s = sqrt(lambda)
            rx *= s
            ry *= s
        }
        let rx2 = rx * rx
        let ry2 = ry * ry
        let x1p2 = x1p * x1p
        let y1p2 = y1p * y1p
        let num = max(0, rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2)
        let den = max(1e-9, rx2 * y1p2 + ry2 * x1p2)
        let coef = (largeArc == sweep ? -1.0 : 1.0) * sqrt(num / den)
        let cxp = coef * (rx * y1p / ry)
        let cyp = coef * (-ry * x1p / rx)
        let cx = cosPhi * cxp - sinPhi * cyp + (p1.x + p2.x) * 0.5
        let cy = sinPhi * cxp + cosPhi * cyp + (p1.y + p2.y) * 0.5

        func vecAngle(_ ux: CGFloat, _ uy: CGFloat, _ vx: CGFloat, _ vy: CGFloat) -> CGFloat {
            let dot = ux * vx + uy * vy
            let len = max(1e-9, sqrt(ux * ux + uy * uy) * sqrt(vx * vx + vy * vy))
            let a = acos(max(-1.0, min(1.0, dot / len)))
            return (ux * vy - uy * vx < 0) ? -a : a
        }

        let ux = (x1p - cxp) / rx
        let uy = (y1p - cyp) / ry
        let vx = (-x1p - cxp) / rx
        let vy = (-y1p - cyp) / ry
        let theta1 = vecAngle(1, 0, ux, uy)
        var dTheta = vecAngle(ux, uy, vx, vy)
        if !sweep && dTheta > 0 { dTheta -= 2 * .pi }
        if sweep && dTheta < 0 { dTheta += 2 * .pi }

        let segments = max(2, Int(ceil(abs(dTheta) / (.pi / 6.0))))
        for s in 1...segments {
            let t = theta1 + dTheta * CGFloat(s) / CGFloat(segments)
            let ex = rx * cos(t)
            let ey = ry * sin(t)
            let px = cosPhi * ex - sinPhi * ey + cx
            let py = sinPhi * ex + cosPhi * ey + cy
            path.addLine(to: CGPoint(x: px, y: py))
        }
    }
}

// MARK: - Built-in Wallpaper & Thumbnail Asset Loader

public final class WallpaperAssetLoader: @unchecked Sendable {
    public static let shared = WallpaperAssetLoader()

    private let cache = NSCache<NSString, NSImage>()
    private let searchDirs: [URL]

    private init() {
        var dirs: [URL] = []
        if let res = Bundle.main.resourceURL {
            dirs.append(res.appendingPathComponent("wallpapers", isDirectory: true))
        }
        let cwd = URL(fileURLWithPath: FileManager.default.currentDirectoryPath, isDirectory: true)
        dirs.append(cwd.appendingPathComponent("public/wallpapers", isDirectory: true))
        // Walk up from executable path to find repo `public/wallpapers` in dev/test runs
        var walk = Bundle.main.bundleURL.deletingLastPathComponent()
        for _ in 0..<8 {
            let candidate = walk.appendingPathComponent("public/wallpapers", isDirectory: true)
            if FileManager.default.fileExists(atPath: candidate.path) {
                dirs.append(candidate)
                break
            }
            let parent = walk.deletingLastPathComponent()
            if parent.path == walk.path { break }
            walk = parent
        }
        self.searchDirs = dirs
    }

    public func image(for value: String, thumbnail: Bool = false) -> NSImage? {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let cacheKey = "\(thumbnail ? "thumb:" : "full:")\(trimmed)" as NSString
        if let hit = cache.object(forKey: cacheKey) {
            return hit
        }

        // Direct absolute path support (user uploaded custom image)
        if !trimmed.hasPrefix("/wallpapers/"), FileManager.default.fileExists(atPath: trimmed),
           let img = Self.loadSRGBImage(atPath: trimmed) {
            cache.setObject(img, forKey: cacheKey)
            return img
        }

        let filename = URL(fileURLWithPath: trimmed).lastPathComponent
        guard !filename.isEmpty else { return nil }

        for dir in searchDirs {
            let primary = thumbnail
                ? dir.appendingPathComponent("thumbs", isDirectory: true).appendingPathComponent(filename)
                : dir.appendingPathComponent(filename)
            if FileManager.default.fileExists(atPath: primary.path),
               let img = Self.loadSRGBImage(atPath: primary.path) {
                cache.setObject(img, forKey: cacheKey)
                return img
            }
            if thumbnail {
                let fallback = dir.appendingPathComponent(filename)
                if FileManager.default.fileExists(atPath: fallback.path),
                   let img = Self.loadSRGBImage(atPath: fallback.path) {
                    cache.setObject(img, forKey: cacheKey)
                    return img
                }
            }
        }
        return nil
    }

    private static func loadSRGBImage(atPath path: String) -> NSImage? {
        guard let nsImg = NSImage(contentsOfFile: path) else { return nil }
        guard let cg = nsImg.cgImage(forProposedRect: nil, context: nil, hints: nil),
              let srgb = CGColorSpace(name: CGColorSpace.sRGB),
              let retagged = cg.copy(colorSpace: srgb) else {
            return nsImg
        }
        return NSImage(cgImage: retagged, size: NSSize(width: retagged.width, height: retagged.height))
    }
}

// MARK: - Brand Logo, Menu Bar Icons & Canonical Cursor Sprite Catalog

public final class BundledAssetLoader: @unchecked Sendable {
    public static let shared = BundledAssetLoader()

    private let cache = NSCache<NSString, NSImage>()
    private let searchRoots: [URL]

    private init() {
        var roots: [URL] = []
        if let res = Bundle.main.resourceURL {
            roots.append(res)
        }
        func appendAncestors(startingAt start: URL) {
            var walk = start
            for _ in 0..<10 {
                let pub = walk.appendingPathComponent("public", isDirectory: true)
                let srcAssets = walk.appendingPathComponent("src/assets", isDirectory: true)
                if FileManager.default.fileExists(atPath: srcAssets.path) {
                    roots.append(srcAssets)
                }
                if FileManager.default.fileExists(atPath: pub.path) {
                    roots.append(pub)
                    break
                }
                let parent = walk.deletingLastPathComponent()
                if parent.path == walk.path { break }
                walk = parent
            }
        }
        appendAncestors(startingAt: URL(fileURLWithPath: FileManager.default.currentDirectoryPath, isDirectory: true))
        appendAncestors(startingAt: Bundle.main.bundleURL.deletingLastPathComponent())
        appendAncestors(startingAt: URL(fileURLWithPath: #filePath).deletingLastPathComponent())
        self.searchRoots = roots
    }

    public func resolveFile(named filename: String) -> URL? {
        for root in searchRoots {
            let cand = root.appendingPathComponent(filename)
            if FileManager.default.fileExists(atPath: cand.path) {
                return cand
            }
        }
        if let resolved = try? OpenScreenAppServices.resolveBundledAssetPath(filename),
           FileManager.default.fileExists(atPath: resolved) {
            return URL(fileURLWithPath: resolved)
        }
        return nil
    }

    public func brandMarkImage() -> NSImage? {
        if let hit = cache.object(forKey: "brand:openscreen-mark") {
            return hit
        }
        guard let url = resolveFile(named: "openscreen-mark.png") ?? resolveFile(named: "openscreen.png"),
              let img = NSImage(contentsOf: url) else {
            return nil
        }
        cache.setObject(img, forKey: "brand:openscreen-mark")
        return img
    }

    public func trayIconImage(isRecording: Bool) -> NSImage? {
        let key: NSString = isRecording ? "tray:recording" : "tray:idle"
        if let hit = cache.object(forKey: key) {
            return hit
        }
        if isRecording {
            guard let url = resolveFile(named: "rec-button.png"),
                  let img = NSImage(contentsOf: url) else {
                return nil
            }
            img.size = NSSize(width: 16, height: 16)
            img.isTemplate = false
            cache.setObject(img, forKey: key)
            return img
        }
        let img1x = resolveFile(named: "trayTemplate.png").flatMap { NSImage(contentsOf: $0) }
        let img2x = resolveFile(named: "trayTemplate@2x.png").flatMap { NSImage(contentsOf: $0) }
        guard img1x != nil || img2x != nil else { return nil }
        let combined = NSImage(size: NSSize(width: 16, height: 16))
        if let rep1x = img1x?.representations.first {
            rep1x.size = NSSize(width: 16, height: 16)
            combined.addRepresentation(rep1x)
        }
        if let rep2x = img2x?.representations.first {
            rep2x.size = NSSize(width: 16, height: 16)
            combined.addRepresentation(rep2x)
        }
        combined.isTemplate = true
        cache.setObject(combined, forKey: key)
        return combined
    }
}

public struct LoadedCursorSprite: @unchecked Sendable {
    public let state: String
    public let path: String
    public let image: NSImage
    public let hotspotX: Float
    public let hotspotY: Float
    public let aspectRatio: Float
}

public final class CursorAssetCatalog: @unchecked Sendable {
    public static let shared = CursorAssetCatalog()

    public let themes: [CursorThemeCatalogEntryDTO]
    private let spriteCache = NSCache<NSString, NSImage>()

    private static let fallbackThemes: [(String, String)] = [
        ("default", "Default"),
        ("studio-ink", "Studio Ink"),
        ("prism-glow", "Prism Glow"),
        ("pop-coral", "Pop Coral"),
        ("pixel-candy", "Pixel Candy"),
        ("star-sprout", "Star Sprout"),
        ("glass-lens", "Glass Lens"),
        ("touch", "Touch"),
    ]

    private init() {
        if let fromRust = try? OpenScreenAppServices.cursorThemes(), !fromRust.isEmpty {
            self.themes = fromRust
        } else {
            self.themes = Self.fallbackThemes.map { id, label in
                if id == "touch" {
                    let diskPath = BundledAssetLoader.shared.resolveFile(named: "cursors/touch/disk.png")?.path ?? ""
                    let sprites = diskPath.isEmpty ? [] : [
                        ResolvedCursorSpriteDTO(state: "arrow", path: diskPath, hotspotX: 0.5, hotspotY: 0.5)
                    ]
                    return CursorThemeCatalogEntryDTO(id: id, label: label, sprites: sprites)
                }
                let arrowPath = BundledAssetLoader.shared.resolveFile(named: "cursors/\(id)/arrow.png")?.path
                    ?? BundledAssetLoader.shared.resolveFile(named: "cursors/default/arrow.png")?.path
                    ?? ""
                let sprites = arrowPath.isEmpty ? [] : [
                    ResolvedCursorSpriteDTO(state: "arrow", path: arrowPath, hotspotX: 0.1205, hotspotY: 0.0881)
                ]
                return CursorThemeCatalogEntryDTO(id: id, label: label, sprites: sprites)
            }
        }
    }

    public func normalizedThemeId(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if themes.contains(where: { $0.id == trimmed }) {
            return trimmed
        }
        return "default"
    }

    public func spriteMeta(theme: String, state: String = "arrow") -> ResolvedCursorSpriteDTO? {
        let normTheme = normalizedThemeId(theme)
        let normState = state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let entry = themes.first(where: { $0.id == normTheme }) ?? themes.first
        if let match = entry?.sprites.first(where: { $0.state == normState }) {
            return match
        }
        return entry?.sprites.first(where: { $0.state == "arrow" }) ?? entry?.sprites.first
    }

    public func sprite(theme: String, state: String = "arrow") -> LoadedCursorSprite? {
        guard let meta = spriteMeta(theme: theme, state: state), !meta.path.isEmpty else {
            return nil
        }
        let img: NSImage
        if let cached = spriteCache.object(forKey: meta.path as NSString) {
            img = cached
        } else if let loaded = NSImage(contentsOfFile: meta.path) {
            spriteCache.setObject(loaded, forKey: meta.path as NSString)
            img = loaded
        } else {
            return nil
        }
        let pxSize = img.representations.first.map { CGSize(width: $0.pixelsWide, height: $0.pixelsHigh) } ?? img.size
        let w = max(1.0, Float(pxSize.width > 0 ? pxSize.width : img.size.width))
        let h = max(1.0, Float(pxSize.height > 0 ? pxSize.height : img.size.height))
        return LoadedCursorSprite(
            state: meta.state,
            path: meta.path,
            image: img,
            hotspotX: meta.hotspotX,
            hotspotY: meta.hotspotY,
            aspectRatio: w / h
        )
    }
}
