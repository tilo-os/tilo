/// A binary buffer with hex rows, modified bytes, and data inspector findings.
scenario "a binary buffer" {
    let lib = root Library
    let doc = lib.documents.insert(
        Document(name: "firmware.bin", path: "/home/ada/firmware.bin", length: 64, edited: 2),
    )
    doc.desks.insert(
        Desk(
            cursor: 4,
            column: "hex",
            mode: "overwrite",
            endian: "little",
            first: 0,
            columns: 16,
            panel: "inspector",
            rows: [
                "7f454c46020101000000000000000000",
                "02003e00010000007856341200000000",
                "4000000000000000b810000000000000",
                "0000000040003800090040001e001b00",
            ],
            changed: [
                "0000110000000000",
                "0000000000000000",
                "0000000000000000",
                "0000000000000000",
            ],
            findings: ["u8\t2", "u16\t258", "u32\t65794", "ASCII\tELF"],
        ),
    )
}
