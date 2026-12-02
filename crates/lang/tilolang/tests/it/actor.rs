//! `Actor`: values come from the host, never from text.

use crate::common::{codes, compile_body, validate};

const MESSAGE: &str = "type Part {\n    body: Text\n    invocation: Option<host.Invocation>\n}\n\
type Message {\n    author: Actor\n    parts: Collection<Part>\n}\n\
type Room {\n    messages: Collection<Message>\n}\n";

tilo_test_env::scenario! {
    /// `Actor`: values come from the host, never from text.
    fn a_actor_comes_from_the_host_and_never_from_text;

    phase an_action_records_the_invoker_and_compares_actors;
    {
        let c = compile_body(&format!(
            "{MESSAGE}action post(r: Room, text: Text) {{\n    let m = r.messages.insert(Message(author: invoker))\n    let p = m.parts.insert(Part(body: text))\n    run_block(p, text)\n}}\n\
fn mine(m: Message, p: Actor) -> Bool {{\n    return m.author == p\n}}\n\
view v(m: Message) {{\n    text(m.author.name() ?? \"unnamed\")\n    text(\"by {{m.author}}\")\n}}"
        ));
        validate(&c.wasm);
        let post = c
            .meta
            .actions
            .iter()
            .find(|a| a.name == "post")
            .expect("post");
        assert_eq!(post.class, tilolang::types::EffectClass::Undoable);
        assert_eq!(c.meta.fns[0].params[1].ty, "Actor");
    }

    phase nothing_in_the_language_makes_a_actor_from_text;
    {
        assert_eq!(
            codes(&format!(
                "{MESSAGE}action post(r: Room) {{\n    r.messages.insert(Message(author: \"agent:x\"))\n}}"
            )),
            vec!["E020"],
            "text is not an actor"
        );
        assert!(
            !codes("fn p() -> Actor {\n    return Actor(\"agent:x\")\n}").is_empty(),
            "there is no constructor"
        );
        assert!(
            !codes("fn p(t: Text) -> Actor {\n    return t\n}").is_empty(),
            "and no conversion"
        );
    }

    phase an_action_and_a_view_read_the_invoker;
    {
        assert!(
            codes("view v() {\n    text(invoker.name() ?? \"unnamed\")\n}").is_empty(),
            "a view words the unnamed member itself"
        );
        assert!(
            !codes("fn f() -> Text {\n    return invoker.name()\n}").is_empty(),
            "the invoker's name is optional, never a text of its own"
        );
        assert_eq!(
            codes("fn f() -> Actor {\n    return invoker\n}"),
            vec!["E049"]
        );
    }

    phase a_requirement_reads_the_invoker_who_would_invoke_it_where_it_is_offered;
    {
        assert!(
            codes(
                "type Note {\n    text: Text\n}\naction edit(n: Note, text: Text) {\n    require created(n)?.who == .some(invoker) \"Only its author\"\n    n.text = text\n}"
            )
            .is_empty(),
            "a requirement on who invokes the action"
        );
    }

    phase actions_views_and_fns_take_a_actor;
    {
        assert!(
            codes("action a(p: Actor) {\n}").is_empty(),
            "a person the action acts on; who acts is `invoker`"
        );
        assert!(codes("fn f(p: Actor) -> Actor {\n    return p\n}").is_empty());
        assert!(
            codes("view v(p: Actor) {\n    text(p.name() ?? \"unnamed\")\n}").is_empty()
        );
    }

    phase run_block_needs_a_part_with_an_invocation_field;
    {
        assert_eq!(
            codes(
                "type P {\n    body: Text\n}\ntype R {\n    ps: Collection<P>\n}\naction a(r: R) {\n    let p = r.ps.insert(P(body: \"x\"))\n    run_block(p, \"x\")\n}"
            ),
            vec!["E020"]
        );
        assert_eq!(
            codes(&format!(
                "{MESSAGE}fn f(p: Part) -> Int {{\n    run_block(p, \"x\")\n    return 1\n}}"
            )),
            vec!["E047"],
            "only an action may queue a block"
        );
    }

    phase an_action_does_not_take_who_acted;
    {
        // A workspace record's `author` is who did it, and only `invoker` writes it.
        const ROOM: &str = "type Message {\n    text: Text\n    author: Actor\n}\ntype Room {\n    name: Text\n    messages: Collection<Message>\n}\nroot room: Room\nview room_page(r: Room) {\n    text(r.name)\n}\ndefault view room_page for Room\n";
        assert_eq!(
            codes(&format!(
                "{ROOM}action post(r: Room, who: Actor) {{\n    r.messages.insert(Message(text: \"hi\", author: who))\n}}"
            )),
            vec!["E154"],
            "a record's author is `invoker`, never the member a caller names"
        );
        assert_eq!(
            codes(&format!(
                "{ROOM}action claim(m: Message, who: Actor) {{\n    m.author = who\n}}"
            )),
            vec!["E154"],
            "and writing it by assignment is the same hole"
        );
        // The same action with `invoker` is what the language asks for.
        assert!(
            codes(&format!(
                "{ROOM}action post(r: Room) {{\n    r.messages.insert(Message(text: \"hi\", author: invoker))\n}}"
            ))
            .is_empty(),
            "the actor read in the body"
        );
    }

    phase a_parameter_names_the_member_the_change_is_about;
    {
        // Whom a task is for: another member, not who assigned it.
        assert_eq!(
            codes(
                "type Task {\n    title: Text\n    assignee: Option<Actor>\n}\nroot tasks: Task\nview tasks_page(t: Task) {\n    text(t.title)\n}\ndefault view tasks_page for Task\naction assign(t: Task, who: Option<Actor>) {\n    t.assignee = who\n}"
            ),
            Vec::<String>::new(),
            "`assignee` names the member a change is about"
        );
        // How this device plays someone: its person's own setting, not the workspace's record of
        // who did something.
        assert_eq!(
            codes(
                "type Hearing {\n    people: Collection<Heard>\n}\ntype Heard {\n    who: Actor\n    percent: Int\n}\ndevice root hearing: Hearing\nview hearing_page(h: Hearing) {\n    text(h.people.len().to_text())\n}\ndefault view hearing_page for Hearing\naction set_hearing(h: Hearing, who: Actor, percent: Int) {\n    h.people.insert(Heard(who: who, percent: percent))\n}"
            ),
            Vec::<String>::new(),
            "a device's own record of a person is not who acted"
        );
    }

}
