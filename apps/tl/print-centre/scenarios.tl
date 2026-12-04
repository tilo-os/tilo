// Populated print centre with two printers, toner levels, active jobs, and a scanner.
scenario "printers and jobs ready" {
    stage(
        device.printers,
        device.Printers(
            serving: true,
            pending: [],
            problem: .none,
            queues: [
                device.PrinterQueue(
                    name: "Studio LaserJet",
                    state: .ready,
                    default: true,
                    accepting: true,
                    reason: .none,
                    reason_code: .none,
                    supplies: [
                        device.PrinterSupply(
                            name: "Black Toner",
                            color: .some("#1f2328"),
                            level: .some(74),
                        ),
                        device.PrinterSupply(
                            name: "Cyan Toner",
                            color: .some("#0ea5e9"),
                            level: .some(48),
                        ),
                        device.PrinterSupply(
                            name: "Magenta Toner",
                            color: .some("#ec4899"),
                            level: .some(18),
                        ),
                        device.PrinterSupply(
                            name: "Yellow Toner",
                            color: .some("#eab308"),
                            level: .some(62),
                        ),
                    ],
                    reachable: true,
                    media: ["A4", "Letter"],
                    default_media: .some("A4"),
                ),
                device.PrinterQueue(
                    name: "Label Writer",
                    state: .paused,
                    default: false,
                    accepting: true,
                    reason: .some("Out of labels"),
                    reason_code: .some(.out-of-paper),
                    supplies: [],
                    reachable: true,
                    media: ["62mm"],
                    default_media: .some("62mm"),
                ),
            ],
            jobs: [
                device.PrintJob(
                    id: "job-104",
                    title: "Q4 Architecture Review.pdf",
                    owner: "ada",
                    size_bytes: 2457600,
                    submitted: "2026-12-04 09:50",
                    destination: "Studio LaserJet",
                    state: .printing,
                    progress: .some(65),
                ),
                device.PrintJob(
                    id: "job-105",
                    title: "Shipping Manifest.pdf",
                    owner: "ada",
                    size_bytes: 418200,
                    submitted: "2026-12-04 09:52",
                    destination: "Studio LaserJet",
                    state: .waiting,
                    progress: .none,
                ),
            ],
            nearby: [
                device.DiscoveredPrinter(
                    uri: "ipp://hallway-printer.local:631/ipp/print",
                    name: "Hallway Copier",
                    location: .some("2nd Floor"),
                ),
            ],
        ),
    )
    stage(
        device.scanners,
        device.Scanners(
            available: true,
            pending: [],
            problem: .none,
            found: [
                device.ScannerShown(
                    device: "airscan:e0:Studio LaserJet",
                    description: "Studio LaserJet Flatbed & ADF",
                ),
            ],
        ),
    )
}
