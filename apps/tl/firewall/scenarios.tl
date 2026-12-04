// Populated firewall with active zones, rules, and recent blocked traffic.
scenario "an active firewall with zones" {
    stage(
        device.firewall,
        device.Firewall(
            serving: true,
            read_error: .none,
            problem: .none,
            enabled: true,
            panic_mode: false,
            default_zone: "home",
            pending: [],
            blocked_total: 42,
            blocked_window_minutes: 60,
            blocked_read_at_ms: 1795500600000,
            blocked_error: .none,
            blocked_note: .none,
            zones: [
                device.FirewallZone(
                    kind: "home",
                    target: "default",
                    interfaces: ["wlp2s0"],
                    services: ["ssh", "mdns", "dhcpv6-client"],
                    rules: [
                        device.FirewallRule(
                            service: "",
                            port: "8080",
                            proto: "tcp",
                            verdict: "allow",
                            source: "192.168.1.0/24",
                            enabled: true,
                        ),
                    ],
                    masquerade: false,
                ),
                device.FirewallZone(
                    kind: "public",
                    target: "default",
                    interfaces: ["enp3s0"],
                    services: ["dhcpv6-client"],
                    rules: [],
                    masquerade: false,
                ),
                device.FirewallZone(
                    kind: "work",
                    target: "default",
                    interfaces: [],
                    services: ["ssh", "https"],
                    rules: [],
                    masquerade: false,
                ),
            ],
            blocked: [
                device.BlockedGroup(
                    verdict: "drop",
                    protocol: "tcp",
                    port: .some("23"),
                    interface: .some("wlp2s0"),
                    packets: 28,
                    sources: 4,
                    last_seen_ms: 1795500550000,
                    buckets: [2, 4, 3, 5, 6, 4, 2, 2],
                    window_minutes: 60,
                ),
                device.BlockedGroup(
                    verdict: "drop",
                    protocol: "udp",
                    port: .some("1900"),
                    interface: .some("wlp2s0"),
                    packets: 14,
                    sources: 2,
                    last_seen_ms: 1795500500000,
                    buckets: [1, 2, 2, 1, 3, 2, 1, 2],
                    window_minutes: 60,
                ),
            ],
        ),
    )
}
