/// This device's server after its person chose to take anyone's work, kept in two workspaces
/// that still list it as taking none of their members' work: one line for each, naming the
/// workspace whose admin has to allow it.
scenario "a server waiting for admins" {
    stage(
        device.server,
        device.Server(
            configured: true,
            problem: .none,
            waits_for_admin_in: ["Design studio", "Neighbourhood allotment garden association"],
            web: device.Web(domain: .some("home.example.org")),
            work: device.Work(
                from: .anyone,
                when: device.WorkWhen(
                    charging_only: false,
                    free_cpu_percent: 25,
                    free_memory_percent: 25,
                ),
            ),
            services: device.Services(app_serving: true),
        ),
    )
    let s = root Settings
    s.pane = "server"
}
