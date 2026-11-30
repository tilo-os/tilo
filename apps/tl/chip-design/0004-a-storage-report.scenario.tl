/// An imported analytical storage report, as a person reads it.
scenario "a storage report" -> Report {
    let p = root Project
    let report = p.reports.insert(
        Report(
            digest: "9c1f4a05d3b6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f70",
            source: "",
            schema_version: 1,
            model: "Synthetic/Contract-Example",
            revision: "ad835591193cff5d2a231485cab35f8654c71287",
            config_sha256: "d10c076a600d7f526026e4dcde3de46b616ff4cf26d1d265e1ecf96781ef8020",
            evidence: "analytical_storage_bound",
            batch_size: 1,
            packed_weight_bytes: 512,
            cache: .bound,
            attention_layers: 2,
            kv_elements: 2048,
            kv_bytes: 4096,
            cache_excludes: [
                "recurrent_state",
                "convolution_state",
                "scales",
                "padding",
                "workspace",
                "batching",
            ],
            not_estimated: [
                "silicon_area",
                "power",
                "tokens_per_second",
                "coding_quality",
                "total_runtime_memory",
            ],
            limitations: [
                "SYNTHETIC contract example. Model, revisions, digests and all values are authored fixtures; no experiment or checkpoint is represented.",
                "Weight bound assumes uniform precision; excludes scales, padding and duplicated storage.",
                "Logical parameter count is a user assumption, not inferred from packed tensor inventory.",
                "Open-weight access does not by itself establish hardware commercialization rights.",
                "Snapshot digest checks integrity, not publisher authentication.",
                "Precision is a storage assumption; quantization quality has not been validated.",
            ],
        ),
    )
    report.assumptions.logical_parameters = 1024
    report.assumptions.weight_bits = 4
    report.assumptions.kv_bits = 16
    report.assumptions.context_tokens = 64
    report
}
