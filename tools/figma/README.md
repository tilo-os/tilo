# Tilo Views

Open the plugin in the design system file to resolve local Tilo components, icons and
appearance variables. In a blank file it draws fallback controls. It prefers Tilo Sans
and reports the font and instance count after import.

1. Start with the Quick Settings example or paste a complete tilolang view. Select a
   definition. Preview bindings are a JSON object keyed by expression, such as
   `{"level":0.75,"volume":0.5,"sound.muted":false}`. They never change the source.
2. Import the view. Select the frame or one of its children. Turn on live source review
   or use Review edits after changing the design. To resume later, load the same source
   and definition.
3. Review the proposed text and download a separate file. Compare it with the original
   and run the normal app checks before taking the change.

The plugin projects direct layout and ui calls. It shows one iteration and all branches,
doesn't expand user-defined views, and doesn't run actions. A PNG from a headless app shot
or the JSON InspectionSnapshot from an inspect run can be imported beside the design
for comparison. These are fixed references. Files are processed inside the plugin.
Use sample data appropriate for everyone with access to the design.

Export covers literal labels, existing named rhythm gaps and uniform padding, row/stack
direction, and adjacent child order within those layouts. Keep conditions and comments
in place. Changes to visual details, dynamic expressions, variants and reference layers
stay in Figma. The tool never writes into a checkout or pushes edits to shared tokens.

## Build

Run `node tools/figma/build.mjs COMMAND` with the relaunch command from the target
Figma plugin manifest. Use the complete code.ts and ui.html from target/figma for the
plugin update. The build reads the checked-in UI catalogue and the shell's levels view.
The target needs the Figma Design editor, dynamic page access and PropsKit.
Run `t exec --no-build -- node --test tools/figma/source.test.mjs` for source editing checks.

## Refresh native shell references with an agent

Build the renderer from the checkout with
`t cargo build --locked -p tilolang-cli --bin tilolang`. From the repository root run
`node tools/figma/shells.mjs > /tmp/tilo-shells.json`. To reuse a reviewed set of
captures, pass `--from <shot-directory>`. Only the four named headless scenarios in
both themes are included. Inspect them before sharing.

In the intended design file, run the manifest’s `code` through Figma MCP
`use_figma`. Pass the returned `currentPageId` and ordered `nodeIds` to
`upload_assets` with the same count and FIT scaling. POST each corresponding
`files[i].path` as raw image/png to upload URL i. Verify the fills in the file.
Keep upload URLs out of logs and source control. Delete temporary captures after review.

This refreshes the eight named rectangles in Native shells in place. Keep their
names stable. Editable explorations and annotations stay separate. For a design
change, review the proposed source diff, run the affected app checks and regenerate
the references. Refresh is explicit and never copies private desktop contents.
