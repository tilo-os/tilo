/// A structural design with the person connecting from the RMS output.
scenario "connecting two operators" -> Port {
    let p = root Project
    let rms = p.operators.insert(
        Operator(node: "rms", kind: .rms_norm, shape: [4, 8], normalization_width: 8, x: 0, y: 0),
    )
    rms.inputs.insert(Port(key: "value", data_type: "f32[4, 8]"))
    let result = rms.outputs.insert(Port(key: "result", data_type: "f32[4, 8]"))
    let weighted = p.operators.insert(
        Operator(
            node: "weighted",
            kind: .apply_norm_weight,
            shape: [4, 8],
            normalization_width: 8,
            x: 280,
            y: 0,
        ),
    )
    weighted.inputs.insert(Port(key: "value", data_type: "f32[4, 8]"))
    weighted.inputs.insert(Port(key: "weights", data_type: "f32[8]"))
    weighted.outputs.insert(Port(key: "result", data_type: "f32[4, 8]"))
    // The window opens connecting from the RMS output, the inputs it can feed marked.
    result
}
