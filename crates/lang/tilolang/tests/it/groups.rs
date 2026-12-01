//! A type can say which of its fields are one thing to a person (`group when: start, end`):
//! history then reads a change to any of them as one line under the group's name.

use crate::common::{codes, compile_body};

const EVENT: &str = r"type Event {
    title: Text
    start: Time
    end: Time
    all_day: Bool
    group when: start, end, all_day
}
";

tilo_test_env::scenario! {
    /// A group of fields, as the package describes it and the source prints it.
    fn a_type_groups_fields_that_read_as_one;

    phase the_group_reaches_the_metadata_and_prints_back;
    {
        let compiled = compile_body(EVENT);
        let event = compiled
            .meta
            .types
            .iter()
            .find(|t| t.name == "Event")
            .expect("the type");
        assert_eq!(event.groups.len(), 1);
        assert_eq!(event.groups[0].name, "when");
        assert_eq!(event.groups[0].fields.len(), 3);
        let (module, _) = tilolang::parser::parse_module(&format!("app t.x \"X\"\n{EVENT}"));
        let printed = tilolang::print::print_module(&module.expect("it parses"));
        assert!(printed.contains("group when: start, end, all_day"), "{printed}");
    }

    phase a_group_names_two_fields_of_its_own_type_once;
    {
        let body = |group: &str| {
            format!("type Event {{\n    start: Time\n    end: Time\n    zone: Text\n    {group}\n}}")
        };
        assert_eq!(codes(&body("group when: start")), ["E154"]);
        assert_eq!(codes(&body("group when: start, stop")), ["E154"]);
        assert_eq!(codes(&body("group start: start, end")), ["E154"]);
        assert_eq!(
            codes(&body("group when: start, end\n    group span: end, zone")),
            ["E154"]
        );
    }
}
