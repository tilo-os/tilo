//! The kinds of thing a laid-out window can be wrong about, and how each is named in a
//! report.

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Content reaches past the box it is in, and is cut off or spills over what is next to it.
    Overflow,
    /// Text needs more room than its box gives it, so part of it is not shown.
    ClippedText,
    /// A word a text breaks inside, the line narrower than the word while the row it stands in
    /// had the room: a label cut in two mid-word ("Create" over "d") where the whole fact could
    /// have moved on to the next line.
    BrokenWord,
    Overlap,
    /// Something a person presses or types into is smaller than the design system's minimum.
    SmallHitTarget,
    /// Content is wider than the window or its scroll view, so the page scrolls sideways.
    ScrollsSideways,
    /// A scroll view with no room on the way it scrolls: what it holds cannot be scrolled into
    /// view, so it is lost (a board list whose height came from its content).
    LostContent,
    /// An edge between two device pixels at the display's scale, drawn blurred across both.
    OffPixel,
    /// A page whose content is one row stretched over the
    /// column: a row is a line, and the page around it holds
    /// it.
    BareRow,
    /// The rows of one box stand on different columns: their titles start at different x, or their
    /// content ends at different edges, or a nesting step does not indent by one gutter.
    RaggedColumns,
    /// Two selection shapes at once: a selected box inside
    /// another selected box, the same choice filled twice.
    DoubleSelection,
    /// A screen made for a narrow window holds its content nearer than a gutter to the edge.
    CrampedGutter,
    /// A chevron folding a tree's row stands off the line of the row it folds: the words, the
    /// leading control and the chevron of one row read as two lines.
    ChevronOffLine,
    /// One screen offers the same way to add something several times: two add affordances in one
    /// list, or the same add label on two controls.
    SeveralAdds,
    /// A name a screen reader announces reads as a code identifier rather than as words.
    CodedName,
    /// A destructive control says so with a verb of its own, where every screen must use one.
    UnsharedVerb,
    /// A surface drawn inside another surface of the same kind: a card in a card.
    NestedCard,
    /// A page's "…" in a column rather than at the trailing edge of its title's line: the
    /// overflow button takes a line of its own and shows a lone glyph under the title.
    LoneOverflow,
    /// A heading with nothing in it: a band's height taken over
    /// the content, where a heading is the words its section goes
    /// by.
    EmptyHeading,
    ZeroCount,
    /// A column's header drawing a count the sidebar beside it already draws for the place shown:
    /// the same number twice on one screen.
    RepeatedCount,
    /// A surface hanging over the window, a popover or a sheet, reaching past the window's edges:
    /// what it says there is cut off or cannot be pressed.
    PastWindow,
    /// A column's header row that broke the row's own rule: a title cut off while the row could
    /// have given it more (room left empty beside it, or an action keeping a label it could
    /// show as its icon), or a row that dropped the app's primary action.
    TitleClippedWithRoom,
    /// A word the window shows from a catalogue in another language than the one it speaks: a
    /// window says everything in one language, so a German word in an English window (or the source
    /// in place of a translation the window's own catalogues lack) is a fault.
    MixedLanguage,
    /// An item held open where it stands, outside the list that shows it: the row that opened it
    /// is no row of a list the person sees, or more than one row of one list stands open at a time.
    OpenOutsideList,
    /// A surface with nothing in it: a filled block where a person reads it as a card, a
    /// page or a band, and holding no words and nothing laid out of its own.
    EmptySurface,
    /// A panel that says what it is for and shows nothing under it: its title over an empty
    /// body, so the name of a thing stands where the thing cannot be used.
    HeaderOnly,
    /// A column's header naming the page while the page shows the same words as its own heading, or
    /// in the field it edits its title in: one title on screen, and the page's.
    RepeatedPageTitle,
    /// A back control beside the sidebar toggle in the same bar
    /// row: one corner offering two ways to navigate, where a screen
    /// that went somewhere deeper has one, its way back at the leading
    /// edge.
    DoubleNavigation,
    /// A list or tree whose first level starts more than one nesting step right of the title its
    /// section goes by: a section's title stands on the column its content does, and a first level
    /// keeps no more than the one step a folding chevron hangs in front of it.
    FirstLevelIndent,
    /// One bar showing one control twice: the same action under two ids, the same icon saying the
    /// same words twice, or a second "…" beside the bar's own.
    DuplicateBarControl,
    /// An action that asks for its words as its icon alone in a bar with room for those
    /// words: a glyph nobody can name, where the bar could have said what it does.
    IconOnlyBarAction,
    /// A pane that only says nothing is chosen, taking the window beside
    /// the list it is chosen from: with nothing chosen the list lists for
    /// the whole window, and the pane appears when something opens in it.
    PlaceholderPane,
    /// A selection lift a list painted across the space around what its row shows: the person's
    /// choice filled edge to edge, gutters and all, where a row paints it around its content.
    SelectionBleed,
    /// A window that shows its bar and, under it, a second header row of
    /// its own: two stacked header rows where one bar carries the app's
    /// title, navigation and actions, and the window's controls stand at
    /// its end.
    StackedHeaderRows,
    /// A window whose header names the place it shows while no place in its sidebar stands chosen:
    /// the sidebar offers the place, and the person cannot see which one they are in.
    UnchosenPlace,
    /// A list scrolling inside the page's own scroller: the page scrolls its rows, and the list
    /// inside it keeps a scrollbar of its own and cuts the rows it holds at its edge.
    NestedScroller,
    /// A row's title written a second time in the item the row opened into: the row became the
    /// item, its title once, in the field that edits it.
    RepeatedRowTitle,
    /// A page given a column of its own inside another page: the gutter is counted twice, so what
    /// it holds stands inset from the rows beside it and narrower than them.
    PageInPage,
    /// A window whose view declares one main action that does not stand
    /// in its bar as the primary button: the thing a person is most
    /// likely to do looks like every other control, or is not in the row
    /// at all.
    UnmarkedBarPrimary,
    /// Two words painted in one place: labels whose ink
    /// stands on each other, neither on a surface of its
    /// own.
    TextOnText,
    /// A bar docked at the foot of a column wider than the column the content above it is
    /// read at: an entry that adds to a list spans the window beside the list it adds to.
    DockedColumn,
    /// A surface with rounded corners against the edge of the
    /// column or window it is in: the curve is cut by the edge, or the
    /// surface reads as part of the frame rather than as a card inside
    /// it.
    RoundedOnEdge,
    /// A card or a notice closer to the sibling above or below
    /// it than the toolkit's section gap: the two read as one block,
    /// and a list pressed against a notice says the notice is a row of
    /// it.
    CrampedCard,
    /// A sidebar beside content narrower than a column: the pane beside it is a phone's
    /// screen, so the sidebar folds behind the bar's toggle there and the content takes the window.
    ContentBesideSidebar,
    /// One item shown twice: the document of a row
    /// held open lists an item that stands in the list
    /// again.
    ItemShownTwice,
    /// A group heading taking more room over its first row than one heading band, and a finger's
    /// target where the window is held in the hand: the room a heading needs stands over its line,
    /// so what it names stands as close to it at every width.
    HeadingRoom,
    /// A row indented under nothing: the first row a group's heading heads stands a nesting step in
    /// from the level its list starts at, so the row it stands under is no row of its group.
    OrphanedRow,
    /// A section's heading with no more room over it than under it:
    /// nothing tells it from the block it follows, so a person reads it
    /// as that block's last line rather than as the title of what comes
    /// next.
    CrowdedHeading,
    /// A list beside the page it opens that highlights another row than the one the page
    /// shows: the tree says where the person is, and the page says it somewhere else.
    DetailRowNotChosen,
    /// A column whose header row — the words that name what it shows and the buttons that act on
    /// it — stands only while the window's bar is out: at rest the column starts straight with its
    /// rows, so what names it and acts on it is off the window until the person reaches for the
    /// bar.
    HeaderOnReveal,
    /// A name tag presence draws — who is there, what an agent is doing — over a word of the
    /// window, or a second tag for one actor: the word is lost, and one actor reads as two.
    PresenceTag,
    /// A field holding one line of text, setting it above the middle of the control a person types
    /// into: the band around the line grew (a phone's target) while the line stayed at the top, so
    /// the words float over empty room instead of where the field puts the caret.
    LineOffCentre,
    /// A page's own sections — what links here, the discussion, its history — straight
    /// under the writing the page holds, with no rule between them: a section's heading is set like
    /// the writing's own headings and stands no further from it than they stand from each other, so
    /// what the page says of itself is read as another line of what was written.
    UnruledBody,
    /// An action the window's bar offers that a button in the window offers again: a column's
    /// actions stand in its header row, and the bar holds only what is the window's.
    OfferedTwice,
    /// A page's body set a leading control's width in from the page's gutter while the column
    /// it is read in is a phone's screen: the indent stands under the text a heading's control
    /// leads to, and takes the control's cell out of every line the body has, where a screen that
    /// narrow starts its body on the gutter and keeps the control beside the title.
    IndentedBody,
    /// A list's one group heading saying what the title over the list already says: the same words,
    /// counting the same rows left to do.
    RepeatedGroupTitle,
    /// A row's trailing day fact naming the day the heading over it names: the group, card or
    /// section above the rows says the day, so the row that says it again adds neither a day the
    /// person did not know nor one they can act on.
    RepeatedDayFact,
    /// The first band a list that heads its rows draws — the heading over its first run, or the
    /// first row where the list leaves that heading out — against the box over the list,
    /// with less than a column's content gutter above it: where a page's first block stands.
    HuggingRow,
    /// A pill a list floats over its rows cutting the words it offers: the way back reads as half a
    /// sentence, where a pill floats over what it covers and takes the width its words need.
    ClippedPill,
    /// A scenario whose window did not settle: it still moved after every frame a capture waits
    /// for, so the layouts it would have been read at were not read. Named beside the other
    /// scenarios' findings, so one that never settles does not take the run down with it.
    Unsettled,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Overflow => "overflow",
            Self::ClippedText => "clipped-text",
            Self::BrokenWord => "broken-word",
            Self::Overlap => "overlap",
            Self::SmallHitTarget => "small-hit-target",
            Self::ScrollsSideways => "scrolls-sideways",
            Self::LostContent => "lost-content",
            Self::OffPixel => "off-pixel",
            Self::BareRow => "bare-row",
            Self::RaggedColumns => "ragged-columns",
            Self::DoubleSelection => "double-selection",
            Self::CrampedGutter => "cramped-gutter",
            Self::ChevronOffLine => "chevron-off-line",
            Self::SeveralAdds => "several-adds",
            Self::CodedName => "coded-name",
            Self::UnsharedVerb => "unshared-verb",
            Self::NestedCard => "nested-card",
            Self::LoneOverflow => "lone-overflow",
            Self::EmptyHeading => "empty-heading",
            Self::ZeroCount => "zero-count",
            Self::RepeatedCount => "repeated-count",
            Self::PastWindow => "past-window",
            Self::TitleClippedWithRoom => "title-clipped-with-room",
            Self::MixedLanguage => "mixed-language",
            Self::OpenOutsideList => "open-outside-list",
            Self::EmptySurface => "empty-surface",
            Self::HeaderOnly => "header-only",
            Self::RepeatedPageTitle => "repeated-page-title",
            Self::DoubleNavigation => "double-navigation",
            Self::FirstLevelIndent => "first-level-indent",
            Self::DuplicateBarControl => "duplicate-bar-control",
            Self::IconOnlyBarAction => "icon-only-bar-action",
            Self::PlaceholderPane => "placeholder-pane",
            Self::SelectionBleed => "selection-bleed",
            Self::StackedHeaderRows => "stacked-header-rows",
            Self::UnchosenPlace => "unchosen-place",
            Self::NestedScroller => "nested-scroller",
            Self::RepeatedRowTitle => "repeated-row-title",
            Self::PageInPage => "page-in-page",
            Self::UnmarkedBarPrimary => "unmarked-bar-primary",
            Self::TextOnText => "text-on-text",
            Self::DockedColumn => "docked-column",
            Self::RoundedOnEdge => "rounded-on-edge",
            Self::CrampedCard => "cramped-card",
            Self::ContentBesideSidebar => "content-beside-sidebar",
            Self::ItemShownTwice => "item-shown-twice",
            Self::HeadingRoom => "heading-room",
            Self::OrphanedRow => "orphaned-row",
            Self::CrowdedHeading => "crowded-heading",
            Self::DetailRowNotChosen => "detail-row-not-chosen",
            Self::HeaderOnReveal => "header-on-reveal",
            Self::PresenceTag => "presence-tag",
            Self::LineOffCentre => "line-off-centre",
            Self::UnruledBody => "unruled-body",
            Self::OfferedTwice => "offered-twice",
            Self::IndentedBody => "indented-body",
            Self::RepeatedGroupTitle => "repeated-group-title",
            Self::RepeatedDayFact => "repeated-day-fact",
            Self::HuggingRow => "hugging-row",
            Self::ClippedPill => "clipped-pill",
            Self::Unsettled => "unsettled",
        }
    }
}
