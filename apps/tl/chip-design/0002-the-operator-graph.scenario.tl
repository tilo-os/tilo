/// A structural design: an RMS-norm block wired into a gated multiply.
scenario "the operator graph" -> Operator {
    let p = root Project
    let x = p.operators.insert(
        Operator(node: "input", kind: .input, shape: [4, 8], normalization_width: 8, x: 0, y: 0),
    )
    x.outputs.insert(Port(key: "value", data_type: "f32[4, 8]"))
    let weight = p.operators.insert(
        Operator(
            node: "weight",
            kind: .norm_weight_input,
            shape: [8],
            normalization_width: 8,
            x: 280,
            y: 320,
        ),
    )
    weight.outputs.insert(Port(key: "weights", data_type: "f32[8]"))
    let rms = p.operators.insert(
        Operator(node: "rms", kind: .rms_norm, shape: [4, 8], normalization_width: 8, x: 280, y: 0),
    )
    rms.inputs.insert(Port(key: "value", data_type: "f32[4, 8]"))
    rms.outputs.insert(Port(key: "result", data_type: "f32[4, 8]"))
    let weighted = p.operators.insert(
        Operator(
            node: "weighted",
            kind: .apply_norm_weight,
            shape: [4, 8],
            normalization_width: 8,
            x: 560,
            y: 0,
        ),
    )
    weighted.inputs.insert(Port(key: "value", data_type: "f32[4, 8]"))
    weighted.inputs.insert(Port(key: "weights", data_type: "f32[8]"))
    weighted.outputs.insert(Port(key: "result", data_type: "f32[4, 8]"))
    let gate = p.operators.insert(
        Operator(
            node: "gate",
            kind: .gate_input,
            shape: [4, 8],
            normalization_width: 8,
            x: 0,
            y: 320,
        ),
    )
    gate.outputs.insert(Port(key: "value", data_type: "f32[4, 8]"))
    let silu = p.operators.insert(
        Operator(node: "silu", kind: .silu, shape: [4, 8], normalization_width: 8, x: 560, y: 320),
    )
    silu.inputs.insert(Port(key: "value", data_type: "f32[4, 8]"))
    silu.outputs.insert(Port(key: "result", data_type: "f32[4, 8]"))
    let mul = p.operators.insert(
        Operator(node: "mul", kind: .multiply, shape: [4, 8], normalization_width: 8, x: 840, y: 0),
    )
    mul.inputs.insert(Port(key: "left", data_type: "f32[4, 8]"))
    mul.inputs.insert(Port(key: "right", data_type: "f32[4, 8]"))
    mul.outputs.insert(Port(key: "result", data_type: "f32[4, 8]"))
    let out = p.operators.insert(
        Operator(
            node: "output",
            kind: .projection_input,
            shape: [4, 8],
            normalization_width: 8,
            x: 1120,
            y: 0,
        ),
    )
    out.inputs.insert(Port(key: "value", data_type: "f32[4, 8]"))
    p.connections.insert(
        Connection(
            from_node: "input",
            from_port: "value",
            to_node: "rms",
            to_port: "value",
            digest: "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a",
        ),
    )
    p.connections.insert(
        Connection(
            from_node: "rms",
            from_port: "result",
            to_node: "weighted",
            to_port: "value",
            digest: "1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b",
        ),
    )
    p.connections.insert(
        Connection(
            from_node: "weight",
            from_port: "weights",
            to_node: "weighted",
            to_port: "weights",
            digest: "2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c",
        ),
    )
    p.connections.insert(
        Connection(
            from_node: "gate",
            from_port: "value",
            to_node: "silu",
            to_port: "value",
            digest: "3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d",
        ),
    )
    p.connections.insert(
        Connection(
            from_node: "weighted",
            from_port: "result",
            to_node: "mul",
            to_port: "left",
            digest: "4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e4e",
        ),
    )
    p.connections.insert(
        Connection(
            from_node: "silu",
            from_port: "result",
            to_node: "mul",
            to_port: "right",
            digest: "5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f",
        ),
    )
    p.connections.insert(
        Connection(
            from_node: "mul",
            from_port: "result",
            to_node: "output",
            to_port: "value",
            digest: "6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a",
        ),
    )
    // A connection the design no longer holds: the report says why.
    p.connections.insert(
        Connection(
            from_node: "gate",
            from_port: "value",
            to_node: "mul",
            to_port: "left",
            digest: "7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b",
            active: false,
            reason: "input_occupied",
        ),
    )
    rms
}
