/// A small Python project open in the editor: a source folder with `app.py` and `config.py`,
/// symbols in the outline, breadcrumbs, and Git branch status ready to inspect.
scenario "a python project" {
    let p = root Project
    let src = new_folder(p, name: "src")
    let main_file = new_file(
        p,
        name: "app.py",
        folder: .some(src),
        text: "def greet(name):\n    return name\n\ndef main():\n    print(greet(\"Tilo\"))\n",
    )
    main_file.written = main_file.text
    let cfg = new_file(
        p,
        name: "config.py",
        folder: .some(src),
        text: "class AppConfig:\n    title = \"Tilo\"\n\ndef default_title():\n    return AppConfig.title\n",
    )
    cfg.written = cfg.text
    p.git_is_repo = true
    p.git_branch = "main"
}
