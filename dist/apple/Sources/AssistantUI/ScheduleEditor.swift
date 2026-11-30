import AssistantCore
import SwiftUI

struct ScheduleEditor: View {
    @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording; @Environment(\.dismiss) private var dismiss
    @State private var workdays: UInt8 = 0; @State private var starts: Int?; @State private var ends: Int?
    @State private var keeping: Task<Void, Never>?; @State private var adding: DayTime?; @State private var removing: Set<String> = []

    enum DayTime: String {
        case quiet, focus
        var named: AssistantWords { self == .quiet ? .scheduleQuiet : .scheduleFocus }
        var adds: AssistantWords { self == .quiet ? .scheduleAddQuiet : .scheduleAddFocus }
        var begins: (start: Int, end: Int) { self == .quiet ? (22 * 60, 7 * 60) : (9 * 60, 11 * 60) }
    }
    init(adding: DayTime? = nil) { _adding = State(initialValue: adding) }
    static let weekdays: UInt8 = 0b001_1111, everyDay: UInt8 = 0b111_1111

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 12) {
                Text(AssistantWords.scheduleTitle.said).font(.title15).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                SheetCloseButton(framed: true) { if adding != nil { adding = nil } else { dismiss() } }.tip(AssistantWords.close.said)
            }
            .padding(.horizontal, 20)
            #if os(iOS)
            .padding(.top, phoneSheetGrabber + 4)
            #else
            .padding(.top, 16)
            #endif
            .padding(.bottom, 12)
            Hairline()
            ScrollView {
                VStack(alignment: .leading, spacing: 26) {
                    if let problem = model.problem, !problem.isEmpty { SetupInlineProblem(problem: problem) }
                    work; zone
                    VStack(alignment: .leading, spacing: 20) { times(.quiet); times(.focus); Fine(words: AssistantWords.scheduleHeldNote.said) }
                }.padding(20).frame(maxWidth: .infinity, alignment: .leading)
            }
            Hairline()
            Button(AssistantWords.scheduleAskInChat.said) { dismiss(); model.begin("\(AssistantWords.howIWorkDraft.said) ") }
                .buttonStyle(LinkStyle()).font(.small125).padding(.horizontal, 20).padding(.vertical, 12)
        }
        .background(Token.content)
        #if os(macOS)
        .frame(minWidth: 420, idealWidth: 500, maxWidth: 620, minHeight: 480, idealHeight: 680, maxHeight: 900)
        #else
        .presentationDetents([.large]).presentationDragIndicator(.visible).presentationBackground(Token.content)
        #endif
        .onAppear { take(model.day) }.onChange(of: model.day) { _, d in if keeping == nil { take(d) } }.onDisappear(perform: keepNow)
        .accessibilityElement(children: .contain).accessibilityLabel(AssistantWords.scheduleTitle.said)
    }

    private func groupTitle(_ sign: Drawn.Kind?, _ words: AssistantWords) -> some View {
        HStack(spacing: 7) {
            if let sign { Drawn(sign, side: 15).foregroundStyle(Token.ink3) }
            Text(words.said).font(.tilo(13, .semibold, relativeTo: .subheadline)).foregroundStyle(Token.ink)
        }.accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
    }

    private var work: some View {
        VStack(alignment: .leading, spacing: 12) {
            groupTitle(.calendar, .scheduleWorkdays)
            DayChips(days: Binding(get: { workdays }, set: { workdays = $0; keepSoon() }), locale: wording.locale)
            HStack(spacing: 14) {
                Button(AssistantWords.dayWeekdays.said) { workdays = Self.weekdays; keepSoon() }
                Button(AssistantWords.dayEveryDay.said) { workdays = Self.everyDay; keepSoon() }
            }.buttonStyle(LinkStyle()).font(.small125)
            groupTitle(nil, .scheduleHours).padding(.top, 8)
            if let starts, let ends {
                SpanPickers(start: Binding(get: { starts }, set: { self.starts = $0; keepSoon() }), end: Binding(get: { ends }, set: { self.ends = $0; keepSoon() }))
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text(DaySpan.said(from: starts, to: ends, in: wording.locale)).foregroundStyle(Token.ink2)
                    Text(DaySpan.length(from: starts, to: ends, in: wording.locale)).foregroundStyle(Token.ink3)
                    Spacer(minLength: 0)
                    Button(AssistantWords.scheduleClearHours.said) { self.starts = nil; self.ends = nil; keepSoon() }.buttonStyle(LinkStyle())
                }.font(.small125)
            } else {
                HStack(spacing: 12) {
                    Text(AssistantWords.scheduleNoHours.said).font(.body14).foregroundStyle(Token.ink2)
                    Button(AssistantWords.scheduleSetHours.said) { starts = 9 * 60; ends = 17 * 60; if workdays == 0 { workdays = Self.weekdays }; keepSoon() }.buttonStyle(BoxButtonStyle())
                }
            }
        }
    }

    private var zone: some View {
        let now = model.day?.trimmedZone, device = TimeZone.current.identifier
        return VStack(alignment: .leading, spacing: 10) {
            groupTitle(.globe, .scheduleZone)
            Menu {
                Button(AssistantWords.scheduleZoneOfDevice.said(["zone": ZoneNames.said(device)])) { Task { await model.setDayZone(device) } }
                Divider()
                ForEach(ZoneNames.regions, id: \.name) { r in
                    Menu(r.name) {
                        ForEach(r.zones, id: \.self) { id in
                            Button { Task { await model.setDayZone(id) } } label: { if id == now { Label(ZoneNames.place(id), systemImage: "checkmark") } else { Text(ZoneNames.place(id)) } }
                        }
                    }
                }
            } label: { Text(now.map(ZoneNames.said) ?? AssistantWords.dayUnset.said).font(.tilo(14, .medium)).foregroundStyle(Token.asst) }
            .menuStyle(.borderlessButton).fixedSize()
            .accessibilityLabel(AssistantWords.scheduleZone.said).accessibilityValue(now.map(ZoneNames.said) ?? AssistantWords.dayUnset.said)
        }
    }

    private func times(_ kind: DayTime) -> some View {
        let all = (kind == .quiet ? model.day?.quiet : model.day?.focus) ?? []
        return VStack(alignment: .leading, spacing: 0) {
            groupTitle(kind == .quiet ? .moon : .target, kind.named).padding(.bottom, 4)
            ForEach(all) { w in
                let label = w.label.isEmpty ? kind.named.said : w.label
                HStack(alignment: .center, spacing: 12) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(label).font(.tilo(14, .medium)).foregroundStyle(Token.ink)
                        Flow(spacing: 8, lineSpacing: 2) {
                            Text(DaySpan.said(from: w.startMinute, to: w.endMinute, in: wording.locale)).foregroundStyle(Token.ink2)
                            Text(DayChips.said(w.weekdays, in: wording.locale)).foregroundStyle(Token.ink3)
                        }.font(.small125)
                    }
                    Spacer(minLength: 0)
                    Button(AssistantWords.remove.said) {
                        removing.insert(w.id); Task { await model.removeDayWindow(kind: kind.rawValue, id: w.id); removing.remove(w.id) }
                    }.buttonStyle(LinkStyle()).font(.tilo(13, .medium, relativeTo: .callout)).disabled(removing.contains(w.id)).accessibilityLabel("\(AssistantWords.remove.said): \(label)")
                }.padding(.vertical, 9).bottomHairline()
            }
            if adding == kind { DayTimeForm(kind: kind) { adding = nil }.padding(.top, 10) }
            else { Button(kind.adds.said) { adding = kind }.buttonStyle(BoxButtonStyle()).padding(.top, 10) }
        }
    }

    private func take(_ day: PersonDay?) { workdays = day?.workdays ?? 0; starts = day?.starts; ends = day?.ends }
    private func keepSoon() {
        keeping?.cancel()
        keeping = Task {
            try? await Task.sleep(for: .milliseconds(450)); guard !Task.isCancelled else { return }
            let kept = await model.setDayHours(workdays: workdays, starts: starts, ends: ends)
            guard !Task.isCancelled else { return }; keeping = nil; if !kept { take(model.day) }
        }
    }
    private func keepNow() {
        guard keeping != nil else { return }; keeping?.cancel(); keeping = nil
        let (model, workdays, starts, ends) = (model, workdays, starts, ends)
        Task { await model.setDayHours(workdays: workdays, starts: starts, ends: ends) }
    }
}

private struct DayTimeForm: View {
    let kind: ScheduleEditor.DayTime; let done: () -> Void
    @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording
    @State private var name = ""; @State private var start = 0; @State private var end = 0; @State private var days = ScheduleEditor.everyDay; @State private var isAdding = false
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            TextField(AssistantWords.scheduleName.said, text: $name).textFieldStyle(.plain).font(.body14).padding(.horizontal, 10).padding(.vertical, 7)
                .background(Token.content, in: RoundedRectangle(cornerRadius: Measure.rowRadius, style: .continuous)).onSubmit(add)
            SpanPickers(start: $start, end: $end)
            VStack(alignment: .leading, spacing: 6) {
                DayChips(days: $days, locale: wording.locale, off: .content)
                Text(DayChips.said(days, in: wording.locale)).font(.small12).foregroundStyle(Token.ink3)
            }
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                Button(AssistantWords.cancel.said, action: done).buttonStyle(BoxButtonStyle())
                Button(AssistantWords.add.said, action: add).buttonStyle(BoxButtonStyle(isMain: true)).disabled(days == 0 || isAdding)
            }
        }
        .padding(12).background(Token.raised, in: RoundedRectangle(cornerRadius: Measure.cardRadius, style: .continuous))
        .onAppear { start = kind.begins.start; end = kind.begins.end }.accessibilityElement(children: .contain).accessibilityLabel(kind.adds.said)
    }
    private func add() {
        guard days != 0, !isAdding else { return }; isAdding = true
        Task {
            let kept = await model.addDayWindow(kind: kind.rawValue, label: name.trimmingCharacters(in: .whitespacesAndNewlines),
                                                startMinute: start, endMinute: end, weekdays: days == ScheduleEditor.everyDay ? 0 : days)
            isAdding = false; if kept { done() }
        }
    }
}

private struct SpanPickers: View {
    @Binding var start: Int; @Binding var end: Int
    var body: some View {
        Flow(spacing: 16, lineSpacing: 10) {
            HStack(spacing: 8) { Text(AssistantWords.scheduleStart.said).font(.body14).foregroundStyle(Token.ink2).accessibilityHidden(true); MinutePicker(label: AssistantWords.scheduleStart.said, minute: $start) }
            HStack(spacing: 8) {
                Text(AssistantWords.scheduleEnd.said).font(.body14).foregroundStyle(Token.ink2).accessibilityHidden(true); MinutePicker(label: AssistantWords.scheduleEnd.said, minute: $end)
                if end < start { Text(AssistantWords.scheduleNextDay.said).font(.tag115).foregroundStyle(Token.asst).padding(.horizontal, 8).padding(.vertical, 2).background(Token.asstTint, in: Capsule()).fixedSize() }
            }
        }
    }
}

private struct MinutePicker: View {
    let label: String; @Binding var minute: Int
    private static let midnight = Date(timeIntervalSinceReferenceDate: 0)
    private static let calendar: Calendar = { var c = Calendar(identifier: .gregorian); c.timeZone = .gmt; return c }()
    static func date(_ m: Int) -> Date { midnight.addingTimeInterval(Double(min(max(m, 0), 1439)) * 60) }
    static func minute(of d: Date) -> Int { ((Int((d.timeIntervalSince(midnight) / 60).rounded()) % 1440) + 1440) % 1440 }
    var body: some View {
        DatePicker(label, selection: Binding(get: { Self.date(minute) }, set: { minute = Self.minute(of: $0) }), displayedComponents: .hourAndMinute).labelsHidden()
            #if os(macOS)
            .datePickerStyle(.field)
            #else
            .datePickerStyle(.compact)
            #endif
            .environment(\.timeZone, .gmt).environment(\.calendar, Self.calendar).fixedSize().accessibilityLabel(label)
    }
}

struct DayChips: View {
    @Binding var days: UInt8; let locale: Locale; var off = Token.raised
    var body: some View {
        HStack(spacing: 6) {
            ForEach(0..<7, id: \.self) { bit in
                let isOn = days & UInt8(1 << bit) != 0
                Button { days ^= UInt8(1 << bit) } label: {
                    Text(Self.symbols(locale, short: true)[bit]).font(.tilo(12.5, isOn ? .semibold : .regular, relativeTo: .callout))
                        .foregroundStyle(isOn ? Token.content : Token.ink2).lineLimit(1).minimumScaleFactor(0.7).frame(maxWidth: .infinity, minHeight: 30)
                        .background(isOn ? Token.ink : off, in: RoundedRectangle(cornerRadius: 8, style: .continuous)).contentShape(Rectangle())
                }.buttonStyle(PillPress()).accessibilityLabel(Self.symbols(locale, short: false)[bit]).accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }.frame(maxWidth: 380)
    }
    static func symbols(_ locale: Locale, short: Bool) -> [String] {
        var cal = Calendar(identifier: .gregorian); cal.locale = locale
        let all = short ? cal.shortStandaloneWeekdaySymbols : cal.standaloneWeekdaySymbols
        return all.count == 7 ? (0..<7).map { all[($0 + 1) % 7] } : Array(repeating: "", count: 7)
    }
    static func said(_ days: UInt8, in locale: Locale) -> String {
        let m = days & ScheduleEditor.everyDay
        if m == 0 || m == ScheduleEditor.everyDay { return AssistantWords.dayEveryDay.said }
        if m == ScheduleEditor.weekdays { return AssistantWords.dayWeekdays.said }
        let names = symbols(locale, short: true)
        return (0..<7).filter { m & UInt8(1 << $0) != 0 }.map { names[$0] }.joined(separator: ", ")
    }
}

enum DaySpan {
    static func time(_ minute: Int, in locale: Locale) -> String {
        var cal = Calendar(identifier: .gregorian); cal.timeZone = .gmt; cal.locale = locale
        return Date(timeIntervalSinceReferenceDate: Double(min(max(minute, 0), 1439)) * 60)
            .formatted(Date.FormatStyle(locale: locale, calendar: cal, timeZone: .gmt).hour(.defaultDigits(amPM: .abbreviated)).minute(.twoDigits))
    }
    static func said(from s: Int, to e: Int, in l: Locale) -> String {
        s == e ? AssistantWords.scheduleAllDay.said : (e < s ? AssistantWords.scheduleSpanNextDay : AssistantWords.scheduleSpan).said(["start": time(s, in: l), "end": time(e, in: l)])
    }
    static func length(from s: Int, to e: Int, in l: Locale) -> String {
        Duration.seconds((s == e ? 1440 : ((e - s) + 1440) % 1440) * 60).formatted(.units(allowed: [.hours, .minutes], width: .wide).locale(l))
    }
}

enum ZoneNames {
    struct Region { let name: String; let zones: [String] }
    static let regions: [Region] = {
        var found: [String: [String]] = [:]
        for id in TimeZone.knownTimeZoneIdentifiers { if let s = id.firstIndex(of: "/") { found[String(id[..<s]), default: []].append(id) } }
        return found.keys.sorted().map { Region(name: $0, zones: found[$0]?.sorted() ?? []) }
    }()
    static func place(_ id: String) -> String { (id.firstIndex(of: "/").map { String(id[id.index(after: $0)...]) } ?? id).replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "/", with: ", ") }
    static func said(_ id: String) -> String { id.replacingOccurrences(of: "_", with: " ") }
}
