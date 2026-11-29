# Localized

An example of **localization**.

Every word a person reads is a message. The package writes its words once, in English, where
they belong: the text of its views, its labels and placeholders, its actions' names and what
history says they did. The compiler gives each of them a key of its own, and
`locales/de-DE.ftl` says them in German. Nothing in `app.tl` names a key or picks a language.

A value that varies is an argument named after what is interpolated: `"Welcome, {reader}!"` is
`Welcome, { $reader }!` to a translator, who places it. English picks between its sentences for
none, one and several books in code; the German catalogue says each of them, and picks its own
plural forms with a Fluent selector over the same argument. A window speaks the person's language
when the package ships it, and changes language where it stands.

Read:

- `app.tl`: the words, written once in English.
- `locales/de-DE.ftl`: the German. `tilolang catalogue examples/apps/localized` prints the
  English it translates.
- `crates/lang/tilolang-tilo/tests/example_localized.rs`: plurals per language, switching
  language in an open window, and the pseudo-locale check that finds any text that bypassed the
  catalogue.

Start your own app from it:

```bash
tilolang new my-app --from-example localized
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/localized
tilolang check examples/apps/localized
```

`tilolang examples` lists every example.
