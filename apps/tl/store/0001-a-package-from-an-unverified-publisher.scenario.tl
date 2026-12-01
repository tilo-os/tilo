/// A package file someone handed over, reviewed and not installed yet: nobody the workspace
/// trusts vouches for the key that signed it, so a capture of its page shows how the review says
/// so before the person installs it.
scenario "a package from an unverified publisher" -> App {
    let s = root Store
    let a = s.apps.insert(App(identity: "so.example.counter", name: "Counter", summary: ""))
    a.origin = "local"
    a.registry = "Local package"
    a.trust = "unverified"
    a.key = "075f c388 2fc3 d068"
    a.available = "0.1.0"
    a.details_read = true
    a.publisher = "075fc3882fc3d068a4b1c2d3e4f5061728394a5b6c7d8e9f0a1b2c3d4e5f6071"
    s.reviewed_app = a.identity
    s.reviewed_root = "ee"
    a
}
