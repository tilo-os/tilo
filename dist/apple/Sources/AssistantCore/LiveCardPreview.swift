/// Display data for a shared resource. Actions remain the offers on the containing item,
/// identified and authorized by its source. An app that renders itself can omit the preview.
public enum LiveCardPreview: Hashable, Sendable {
    case mail(to: String, address: String, subject: String, paragraphs: [String], attachment: String?)
    case writer(app: String, people: [WriterPeer], blocks: [WriterBlock])
    case change(branch: String, added: Int, removed: Int, files: Int, testsPassed: Int, state: String)

    public var showsOffers: Bool {
        switch self {
        case .mail, .change: true
        case .writer: false
        }
    }

    public var attachmentName: String? {
        guard case .mail(_, _, _, _, let attachment) = self else { return nil }
        return attachment
    }
}

/// A collaborator present in the document projection.
public struct WriterPeer: Hashable, Sendable {
    public var name: String
    public var initials: String
    public var isPerson: Bool

    public init(name: String, initials: String, isPerson: Bool) {
        self.name = name
        self.initials = initials
        self.isPerson = isPerson
    }
}

/// A section of the Writer preview. A live edit may append a highlighted run and name its author.
public struct WriterBlock: Hashable, Sendable {
    public var heading: String
    public var text: String
    public var fresh: String
    public var caret: String?

    public init(heading: String, text: String, fresh: String = "", caret: String? = nil) {
        self.heading = heading
        self.text = text
        self.fresh = fresh
        self.caret = caret
    }
}
