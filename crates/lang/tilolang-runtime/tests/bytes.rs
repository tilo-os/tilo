//! `Bytes` as a record's field, end to end: a host engine writes a run's output, small and
//! large, into a record; the bytes go inside the document when they are small and to the
//! device's content store when they are large; the record reads them back as the bytes they
//! are, on this device and on another device the document synced to; and an action of the app writes
//! them too.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use crate::support::*;
    use tilolang_runtime::blob::{BlobHost, FileRequest, FileValue, SaveRequest, Saved};
    use tilolang_runtime::meta::FieldKind;
    use tilolang_runtime::origin::OriginWrite;
    use tilolang_runtime::store::{BytesData, FieldSpec, Store as _};
    use tilolang_runtime::{ResourceRef, Runtime, Value};

    const SOURCE: &str = r#"app so.tilo.bytes "Bytes"

type Run {
    output: Bytes
}

action hold(r: Run, text: Text) {
    r.output = Bytes.from_base64(text)
}

action printed_text(r: Run, text: Text) {
    r.output = Bytes.from_text(text)
}

action keep_file(r: Run, f: File) {
    match f.bytes() {
        .ok(bytes) => { r.output = bytes }
        .err(_) => {}
    }
}

action clear(r: Run) {
    r.output = Bytes.from_base64("")
}

view printed(r: Run) {
    text("It printed {r.output.len()} bytes")
}
"#;

    /// This device's content store, in memory: what a large value is kept in, by its hash, and
    /// beside it a store that seals, as a record's content is kept, for content a file names
    /// sealed.
    #[derive(Clone)]
    struct MemoryBlobs(
        Rc<RefCell<HashMap<String, Vec<u8>>>>,
        Rc<tilo_content::ContentStore>,
    );

    impl Default for MemoryBlobs {
        fn default() -> Self {
            Self(
                Rc::default(),
                Rc::new(tilo_content::ContentStore::memory().sealing()),
            )
        }
    }

    impl BlobHost for MemoryBlobs {
        /// As the device's store reads: a reference by its address in either case, and a sealed
        /// one opened by its key. A sealed one's bare address reads what the store holds sealed.
        fn read(&self, hash: &str) -> Option<Vec<u8>> {
            let Some(named) = tilo_content::ContentRef::parse(hash) else {
                return self.0.borrow().get(hash).cloned();
            };
            if named.is_sealed() {
                return self.1.read(hash);
            }
            let held = self.0.borrow().get(named.address()).cloned();
            held.or_else(|| self.1.read(named.address()))
        }

        fn choose(&self, _: &FileRequest) -> Result<Vec<FileValue>, String> {
            Err("no chooser here".to_owned())
        }

        fn save(&self, _: &SaveRequest, _: &[u8]) -> Result<Saved, String> {
            Err("no chooser here".to_owned())
        }

        fn keep(&self, _: &str, _: &str, bytes: &[u8]) -> Result<FileValue, String> {
            let hash = blake3::hash(bytes).to_hex().to_string();
            self.0.borrow_mut().insert(hash.clone(), bytes.to_vec());
            Ok(FileValue::new(
                "bytes",
                "application/octet-stream",
                i64::try_from(bytes.len()).unwrap_or(i64::MAX),
                hash,
            ))
        }
    }

    /// A runtime over `store` with `app` loaded, and the same content store as every other.
    fn runtime_with(store: &ResourceStore, blobs: &MemoryBlobs, app: &App) -> Runtime {
        let rt = Runtime::new(store.clone(), TestAuthority::new()).unwrap();
        app.load(&rt);
        rt.set_blobs(blobs.clone());
        rt
    }

    /// A runtime over `store`, the app compiled and loaded, and the same content store as every
    /// other.
    fn runtime(store: &ResourceStore, blobs: &MemoryBlobs) -> (Runtime, App) {
        let app = App::compile(SOURCE, &[]);
        let rt = runtime_with(store, blobs, &app);
        (rt, app)
    }

    /// The id of the record's `output` field, as the app declares it.
    fn output_field(app: &App) -> String {
        app.meta()
            .types
            .iter()
            .find(|ty| ty.name == "Run")
            .and_then(|ty| ty.fields.iter().find(|field| field.name == "output"))
            .expect("the Run's output field")
            .id
            .clone()
    }

    /// What the store keeps under the record's `output`, without reading it as a value.
    fn stored(store: &ResourceStore, run: &ResourceRef, app: &App) -> BytesData {
        match store
            .read(
                run,
                &FieldSpec {
                    id: output_field(app),
                    kind: FieldKind::Bytes,
                },
            )
            .expect("the field reads")
        {
            tilolang_runtime::store::FieldValue::Bytes(data) => data,
            other => panic!("the field holds {other:?}"),
        }
    }

    /// The id of the `Run` type, as the app declares it: created by its id, since a name more
    /// than one loaded package may declare is ambiguous.
    fn run_type(app: &App) -> String {
        app.meta()
            .types
            .iter()
            .find(|ty| ty.name == "Run")
            .expect("the Run type")
            .id
            .clone()
    }

    /// The host engine writes `output` into `run`, as the engine that runs a command appends what
    /// it printed.
    fn engine_writes(rt: &Runtime, run: &ResourceRef, output: Vec<u8>) {
        rt.write_origin("cmd-engine", None, |change| {
            change.write(vec![OriginWrite::Set {
                target: run.clone(),
                fields: vec![("output".to_owned(), Value::Bytes(Rc::new(output)))],
            }])
        })
        .expect("the engine's write");
    }

    tilo_test_env::scenario! {
        /// A run's output is bytes the record keeps, small beside it and large by reference.
        fn a_runs_output_is_bytes_a_record_keeps;

        phase a_small_output_lives_inside_the_record;
        {
            let blobs = MemoryBlobs::default();
            let store = ResourceStore::in_memory();
            let (rt, app) = runtime(&store, &blobs);
            let run = rt.create(&run_type(&app)).unwrap();

            let printed = b"primes below 20: 2 3 5 7 11 13 17 19\n".to_vec();
            engine_writes(&rt, &run, printed.clone());

            assert_eq!(
                rt.read(&run, "output").unwrap(),
                Value::Bytes(Rc::new(printed.clone())),
                "the bytes read back as they were written"
            );
            assert!(
                matches!(stored(&store, &run, &app), BytesData::Inline(data) if *data == printed),
                "a small value stays inside the record"
            );
        }

        phase a_large_output_is_kept_by_the_content_store;
        {
            let blobs = MemoryBlobs::default();
            let store = ResourceStore::in_memory();
            let (rt, app) = runtime(&store, &blobs);
            let run = rt.create(&run_type(&app)).unwrap();

            let printed: Vec<u8> = (0..5000u32).map(|i| u8::try_from(i % 251).unwrap()).collect();
            engine_writes(&rt, &run, printed.clone());

            assert_eq!(
                rt.read(&run, "output").unwrap(),
                Value::Bytes(Rc::new(printed.clone()))
            );
            match stored(&store, &run, &app) {
                BytesData::Kept { hash, len, .. } => {
                    assert_eq!(len, u64::try_from(printed.len()).unwrap());
                    assert_eq!(
                        blobs.read(&hash).as_deref(),
                        Some(printed.as_slice()),
                        "the bytes are in the content store, not the document"
                    );
                }
                BytesData::Inline(_) => panic!("a large value stays inside the record"),
            }
        }

        phase the_reference_reaches_another_device_and_reads_the_bytes;
        {
            let blobs = MemoryBlobs::default();
            let (a, b) = (Peer::new(), Peer::new());
            let app = App::compile(SOURCE, &[]);
            let ra = runtime_with(&a, &blobs, &app);
            let rb = runtime_with(&b, &blobs, &app);
            let run = ra.create(&run_type(&app)).unwrap();
            sync(&a, &b).unwrap();

            let printed: Vec<u8> = (0..4096u32).map(|i| u8::try_from(i % 253).unwrap()).collect();
            engine_writes(&ra, &run, printed.clone());
            assert_eq!(
                rb.read(&run, "output").unwrap(),
                Value::Bytes(Rc::new(Vec::new())),
                "the other device holds the record but not what was written after it synced"
            );

            sync(&a, &b).unwrap();
            assert_eq!(
                rb.read(&run, "output").unwrap(),
                Value::Bytes(Rc::new(printed)),
                "the other device reads the bytes the reference names, from its content store"
            );
            // The document carries the address; the bytes reach the other device through the
            // content store, not through the change.
            assert!(matches!(stored(&a, &run, &app), BytesData::Kept { .. }));
        }

        phase a_files_bytes_are_kept_as_the_content_they_are;
        {
            let blobs = MemoryBlobs::default();
            let store = ResourceStore::in_memory();
            let (rt, app) = runtime(&store, &blobs);
            let content: Vec<u8> = (0..4096u32).map(|i| u8::try_from(i % 251).unwrap()).collect();
            let address = blake3::hash(&content).to_hex().to_string();
            blobs.0.borrow_mut().insert(address.clone(), content.clone());
            // The same bytes sealed, as a record's content is: kept under the address of what is
            // sealed, which is not the bytes' own.
            let sealed = blobs.1.put(&content).unwrap();
            let sealed_at = tilo_content::ContentRef::parse(&sealed)
                .unwrap()
                .address()
                .to_owned();
            assert_ne!(sealed_at, address, "sealed content is kept under another address");
            // Other bytes, held where the content's address says they are not.
            let other: Vec<u8> = content.iter().map(|byte| byte ^ 0x5a).collect();
            let elsewhere = "ab".repeat(32);
            blobs.0.borrow_mut().insert(elsewhere.clone(), other.clone());
            let other_address = blake3::hash(&other).to_hex().to_string();
            for (named, kept, bytes, why) in [
                (
                    address.to_ascii_uppercase(),
                    (address.clone(), None),
                    &content,
                    "an address in upper case is kept as the address it is",
                ),
                (
                    sealed.clone(),
                    (sealed_at, Some(sealed)),
                    &content,
                    "sealed content is kept by its address and the reference that opens it",
                ),
                (
                    elsewhere,
                    (other_address, None),
                    &other,
                    "bytes a file names by an address that is not theirs are kept by their own",
                ),
            ] {
                let run = rt.create(&run_type(&app)).unwrap();
                let size = i64::try_from(content.len()).unwrap();
                let file = FileValue::new("a.bin", "application/octet-stream", size, named);
                let out = rt
                    .invoke_action(
                        &me(),
                        (
                            app.action("keep_file").as_str(),
                            vec![Value::resource(&run), Value::File(Rc::new(file))],
                        ),
                    )
                    .unwrap();
                assert_eq!(out, tilolang_runtime::InvokeOutcome::Done(Value::Unit), "{why}");
                let BytesData::Kept { hash, sealed, .. } = stored(&store, &run, &app) else {
                    panic!("{why}: a large value is kept by the content store");
                };
                assert_eq!((hash, sealed), kept, "{why}");
                let written = stored(&store, &run, &app).to_json();
                let form = tilo_content::StoredForm::parse(written.as_str().unwrap())
                    .unwrap_or_else(|| panic!("{why}: the record names it in the one stored form"));
                assert_eq!(
                    blobs.read(form.reference()).as_ref(),
                    Some(bytes),
                    "{why}: what the record names reads as the bytes kept"
                );
            }
        }

        phase an_action_writes_bytes_and_a_view_counts_them;
        {
            let blobs = MemoryBlobs::default();
            let store = ResourceStore::in_memory();
            let (rt, app) = runtime(&store, &blobs);
            let run = rt.create(&run_type(&app)).unwrap();

            // `hello`, as the base64 text an action reads it from.
            let out = rt
                .invoke_action(
                    &me(),
                    (app.action("hold").as_str(), vec![Value::resource(&run), Value::text("aGVsbG8=")]),
                )
                .unwrap();
            assert_eq!(out, tilolang_runtime::InvokeOutcome::Done(Value::Unit));
            assert_eq!(
                rt.read(&run, "output").unwrap(),
                Value::Bytes(Rc::new(b"hello".to_vec()))
            );

            let view = rt
                .open_view(&me(), &app.view("printed"), vec![Value::resource(&run)])
                .expect("the view opens");
            let drawn = format!("{:?}", view.tree());
            assert!(
                drawn.contains("It printed 5 bytes"),
                "the view reads the bytes' length: {drawn}"
            );

            // What a run printed, kept as the bytes the text is.
            rt.invoke_action(
                &me(),
                (
                    app.action("printed_text").as_str(),
                    vec![Value::resource(&run), Value::text("café\n")],
                ),
            )
            .unwrap();
            assert_eq!(
                rt.read(&run, "output").unwrap(),
                Value::Bytes(Rc::new("café\n".as_bytes().to_vec()))
            );

            rt.invoke_action(&me(), (app.action("clear").as_str(), vec![Value::resource(&run)]))
                .unwrap();
            assert_eq!(
                rt.read(&run, "output").unwrap(),
                Value::Bytes(Rc::new(Vec::new())),
                "no bytes read as bytes of nothing"
            );
        }
    }
}
