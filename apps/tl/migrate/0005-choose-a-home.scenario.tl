scenario "Choose a home" -> Migration {
    let m = root Migrations
    drives.device = "local"
    drives.homes.insert(
        DiskHome(person: "Sam", location: "Windows", path: "/media/Windows/Users/Sam"),
    )
    drives.homes.insert(
        DiskHome(person: "Robin", location: "Windows", path: "/media/Windows/Users/Robin"),
    )
    drives.homes.insert(
        DiskHome(person: "Sam", location: "macOS · Backup", path: "/media/Backup/Users/Sam"),
    )
    m.migrations.insert(
        Migration(source: "disk", title: "Import from a drive", device: "local", state: .offered),
    )
}
