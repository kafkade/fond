import Foundation

/// A stored calendar day: Gregorian `YYYY-MM-DD` text, never a moment, so
/// travel and daylight saving can't move it (ADR-025 §6.3). Planned meals
/// (#191) and pantry use-by dates (#189) are stored this way. The only place
/// the app converts between a device date and stored text; conversions use an
/// explicit Gregorian calendar, never `Calendar.current`, which on a device set
/// to the Buddhist or Japanese calendar would write another year (#264).
enum CalendarDay {
    private static func gregorian(_ zone: TimeZone) -> Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        return calendar
    }

    /// The stored text for the day `date` falls on in `zone`.
    static func text(for date: Date, in zone: TimeZone = .autoupdatingCurrent) -> String {
        let c = gregorian(zone).dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }

    /// Today's stored text.
    static func today(now: Date = Date(), in zone: TimeZone = .autoupdatingCurrent) -> String {
        text(for: now, in: zone)
    }

    /// Noon on a stored day in `zone`, for display; `nil` unless `text` is a
    /// real `YYYY-MM-DD` date.
    static func date(_ text: String, in zone: TimeZone = .autoupdatingCurrent) -> Date? {
        let parts = text.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 3, parts[0].count == 4, parts[1].count == 2, parts[2].count == 2,
              let y = Int(parts[0]), let m = Int(parts[1]), let d = Int(parts[2]) else { return nil }
        let calendar = gregorian(zone)
        let components = DateComponents(year: y, month: m, day: d, hour: 12)
        guard let date = calendar.date(from: components) else { return nil }
        let back = calendar.dateComponents([.year, .month, .day], from: date)
        return back.year == y && back.month == m && back.day == d ? date : nil
    }

    /// The region's first day of the week, 1 (Sunday) to 7 (Saturday).
    static var firstWeekday: UInt8 { UInt8(clamping: Calendar.autoupdatingCurrent.firstWeekday) }

    // MARK: - Display, in the owner's own calendar and language

    static func weekday(_ text: String) -> String { format(text, .dateTime.weekday(.wide)) }
    static func shortWeekday(_ text: String) -> String { format(text, .dateTime.weekday(.abbreviated)) }
    static func narrowWeekday(_ text: String) -> String { format(text, .dateTime.weekday(.narrow)) }
    static func dayNumber(_ text: String) -> String { format(text, .dateTime.day()) }
    static func month(_ text: String) -> String { format(text, .dateTime.month(.wide).year()) }
    /// "Jan 8".
    static func short(_ text: String) -> String { format(text, .dateTime.month(.abbreviated).day()) }
    /// "Tuesday, January 5", for VoiceOver.
    static func spoken(_ text: String) -> String {
        format(text, .dateTime.weekday(.wide).month(.wide).day())
    }

    /// "Jan 3 – 9" for a week.
    static func range(_ first: String, _ last: String) -> String {
        guard let from = date(first), let to = date(last) else { return "" }
        return (from..<to).formatted(.interval.month(.abbreviated).day())
    }

    private static func format(_ text: String, _ style: Date.FormatStyle) -> String {
        date(text).map { $0.formatted(style) } ?? text
    }
}
