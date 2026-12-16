use std::{borrow::Cow, num::NonZeroU64};

use crate::{
    columnar::Key as StoredKey,
    storage::{
        change::{Unverified, Verified},
        parse, Change as StoredChange, ChangeOp, Chunk, Compressed, ReadChangeOpError,
    },
    types::{ActorId, ChangeHash, ElemId},
    Author,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    stored: StoredChange<'static, Verified>,
    compression: CompressionState,
    len: usize,
}

impl Change {
    pub(crate) fn new(stored: StoredChange<'static, Verified>) -> Self {
        let len = stored.len();
        Self {
            stored,
            len,
            compression: CompressionState::NotCompressed,
        }
    }

    pub(crate) fn new_from_unverified(
        stored: StoredChange<'static, Unverified>,
        compressed: Option<Compressed<'static>>,
    ) -> Result<Self, ReadChangeOpError> {
        let mut len = 0;
        let stored = stored.verify_ops(|_| len += 1)?;
        crate::work::verified_ops(len); // TILO(work-count)
        let compression = if let Some(c) = compressed {
            CompressionState::Compressed(c)
        } else {
            CompressionState::NotCompressed
        };
        Ok(Self {
            stored,
            len,
            compression,
        })
    }

    pub fn author<'a>(&'a self) -> Option<Author<'a>> {
        decode_author_footer(self.stored.extra_bytes())
    }

    pub fn actor_id(&self) -> &ActorId {
        self.stored.actor()
    }

    pub fn actors(&self) -> impl Iterator<Item = &ActorId> {
        Some(self.stored.actor())
            .into_iter()
            .chain(self.stored.other_actors().iter())
    }

    pub fn other_actor_ids(&self) -> &[ActorId] {
        self.stored.other_actors()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn max_op(&self) -> u64 {
        self.stored.start_op().get() + (self.len as u64) - 1
    }

    pub fn start_op(&self) -> NonZeroU64 {
        self.stored.start_op()
    }

    pub fn message(&self) -> Option<&str> {
        self.stored.message()
    }

    pub fn deps(&self) -> &[ChangeHash] {
        self.stored.dependencies()
    }

    pub fn hash(&self) -> ChangeHash {
        self.stored.hash()
    }

    pub fn seq(&self) -> u64 {
        self.stored.seq()
    }

    pub fn timestamp(&self) -> i64 {
        self.stored.timestamp()
    }

    pub fn bytes(&mut self) -> Cow<'_, [u8]> {
        if let CompressionState::NotCompressed = self.compression {
            if let Some(compressed) = self.stored.compress() {
                self.compression = CompressionState::Compressed(compressed);
            } else {
                self.compression = CompressionState::TooSmallToCompress;
            }
        };
        match &self.compression {
            // SAFETY: We just checked this case above
            CompressionState::NotCompressed => unreachable!(),
            CompressionState::TooSmallToCompress => Cow::Borrowed(self.stored.bytes()),
            CompressionState::Compressed(c) => c.bytes(),
        }
    }

    pub fn raw_bytes(&self) -> &[u8] {
        self.stored.bytes()
    }

    pub(crate) fn iter_ops(&self) -> impl Iterator<Item = ChangeOp> + '_ {
        self.stored.iter_ops()
    }

    /// TILO(touches): each operation's object, key and action, without its value.
    pub(crate) fn iter_touches(
        &self,
    ) -> impl Iterator<
        Item = Option<(
            crate::types::ObjId,
            crate::columnar::column_range::Key,
            u64,
        )>,
    > + '_ {
        self.stored.iter_touches()
    }

    pub fn extra_bytes(&self) -> &[u8] {
        self.stored.extra_bytes()
    }

    // TODO replace all uses of this with TryFrom<&[u8]>
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, LoadError> {
        Self::try_from(&bytes[..])
    }

    pub fn decode(&self) -> crate::ExpandedChange {
        crate::ExpandedChange::from(self)
    }

    /// The bytes a signature over this change is made over: its body between the chunk header
    /// (which holds the hash the footer is part of) and the footer.
    #[must_use]
    pub fn signed_body(&self) -> &[u8] {
        &self.stored.bytes[self.stored.header.len()..self.stored.extra_bytes.start]
    }

    /// The footer a device signs this change with, as [`Self::with_signature_footer`] writes it:
    /// the signature bytes alone. Bytes after it would change the change without its identity.
    #[must_use]
    pub fn signature_footer(&self) -> Option<&[u8]> {
        let mut buff = self.stored.extra_bytes();
        let id = leb128::read::unsigned(&mut buff).ok()?;
        let len = leb128::read::unsigned(&mut buff).ok()?;
        (id == SIGNATURE_FOOTER && buff.len() as u64 == len).then_some(buff)
    }

    /// This change with `footer`, a device's signature over it, as its only footer.
    #[must_use]
    pub fn with_signature_footer(&self, footer: &[u8]) -> Self {
        let mut extra = Vec::with_capacity(footer.len() + 8);
        leb128::write::unsigned(&mut extra, SIGNATURE_FOOTER).unwrap();
        leb128::write::unsigned(&mut extra, footer.len() as u64).unwrap();
        extra.extend_from_slice(footer);
        self.with_extra(extra)
    }

    /// This change with `extra` as all the bytes after its body, encoded once.
    fn with_extra(&self, extra: Vec<u8>) -> Self {
        let stored = &self.stored;
        let header_len = stored.header.len();
        let extra_len = extra.len();
        let mut body = stored.bytes[header_len..stored.extra_bytes.start].to_vec();
        body.extend(extra);
        let header = crate::storage::Header::new(crate::storage::ChunkType::Change, &body);
        let mut bytes = Vec::with_capacity(header.len() + body.len());
        header.write(&mut bytes);
        let data_start = bytes.len();
        bytes.extend_from_slice(&body);
        let ops = stored.ops_data.start - header_len..stored.ops_data.end - header_len;
        let extra = body.len() - extra_len..body.len();
        Self {
            stored: StoredChange {
                bytes: Cow::Owned(bytes),
                header,
                dependencies: stored.dependencies.clone(),
                actor: stored.actor.clone(),
                other_actors: stored.other_actors.clone(),
                seq: stored.seq,
                start_op: stored.start_op,
                timestamp: stored.timestamp,
                message: stored.message.clone(),
                ops_meta: stored.ops_meta.clone(),
                ops_data: data_start + ops.start..data_start + ops.end,
                extra_bytes: data_start + extra.start..data_start + extra.end,
                num_ops: stored.num_ops,
                _phantom: std::marker::PhantomData,
            },
            compression: CompressionState::NotCompressed,
            len: self.len,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum CompressionState {
    /// We haven't tried to compress this change
    NotCompressed,
    /// We have compressed this change
    Compressed(Compressed<'static>),
    /// We tried to compress this change but it wasn't big enough to be worth it
    TooSmallToCompress,
}

impl AsRef<StoredChange<'static, Verified>> for Change {
    fn as_ref(&self) -> &StoredChange<'static, Verified> {
        &self.stored
    }
}

impl From<StoredChange<'static, Verified>> for Change {
    fn from(s: StoredChange<'static, Verified>) -> Self {
        Change::new(s)
    }
}
impl From<Change> for StoredChange<'static, Verified> {
    fn from(c: Change) -> Self {
        c.stored
    }
}

#[derive(thiserror::Error, Debug)]
pub enum LoadError {
    #[error("unable to parse change: {0}")]
    Parse(Box<dyn std::error::Error + Send + Sync + 'static>),
    #[error("leftover data after parsing")]
    LeftoverData,
    #[error("wrong chunk type")]
    WrongChunkType,
}

impl<'a> TryFrom<&'a [u8]> for Change {
    type Error = LoadError;

    fn try_from(value: &'a [u8]) -> Result<Self, Self::Error> {
        let input = parse::Input::new(value);
        let (remaining, chunk) = Chunk::parse(input).map_err(|e| LoadError::Parse(Box::new(e)))?;
        if !remaining.is_empty() {
            return Err(LoadError::LeftoverData);
        }
        match chunk {
            Chunk::Change(c) => Self::new_from_unverified(c.into_owned(), None)
                .map_err(|e| LoadError::Parse(Box::new(e))),
            Chunk::CompressedChange(c, compressed) => {
                Self::new_from_unverified(c.into_owned(), Some(compressed.into_owned()))
                    .map_err(|e| LoadError::Parse(Box::new(e)))
            }
            _ => Err(LoadError::WrongChunkType),
        }
    }
}

impl<'a> TryFrom<StoredChange<'a, Unverified>> for Change {
    type Error = ReadChangeOpError;

    fn try_from(c: StoredChange<'a, Unverified>) -> Result<Self, Self::Error> {
        Self::new_from_unverified(c.into_owned(), None)
    }
}

impl From<crate::ExpandedChange> for Change {
    fn from(e: crate::ExpandedChange) -> Self {
        let stored = StoredChange::builder()
            .with_actor(e.actor_id)
            .with_extra_bytes(e.extra_bytes)
            .with_seq(e.seq)
            .with_dependencies(e.deps)
            .with_timestamp(e.time)
            .with_start_op(e.start_op)
            .with_message(e.message)
            .build(e.operations.iter());
        match stored {
            Ok(c) => Change::new(c),
            Err(crate::storage::change::PredOutOfOrder) => {
                // Should never happen because we use `SortedVec` in legacy::Op::pred
                panic!("preds out of order");
            }
        }
    }
}

mod convert_expanded {
    use std::borrow::Cow;

    use crate::{convert, legacy, storage::AsChangeOp, types::ActorId, ScalarValue};

    impl<'a> AsChangeOp<'a> for &'a legacy::Op {
        type ActorId = &'a ActorId;
        type OpId = &'a legacy::OpId;
        type PredIter = std::slice::Iter<'a, legacy::OpId>;

        fn action(&self) -> u64 {
            self.action.action_index()
        }

        fn insert(&self) -> bool {
            self.insert
        }

        fn pred(&self) -> Self::PredIter {
            self.pred.iter()
        }

        fn key(&self) -> convert::Key<'a, Self::OpId> {
            match &self.key {
                legacy::Key::Map(s) => convert::Key::Prop(Cow::Borrowed(s)),
                legacy::Key::Seq(legacy::ElementId::Head) => {
                    convert::Key::Elem(convert::ElemId::Head)
                }
                legacy::Key::Seq(legacy::ElementId::Id(o)) => {
                    convert::Key::Elem(convert::ElemId::Op(o))
                }
            }
        }

        fn obj(&self) -> convert::ObjId<Self::OpId> {
            match &self.obj {
                legacy::ObjectId::Root => convert::ObjId::Root,
                legacy::ObjectId::Id(o) => convert::ObjId::Op(o),
            }
        }

        fn val(&self) -> Cow<'a, crate::ScalarValue> {
            match self.primitive_value() {
                Some(v) => Cow::Owned(v),
                None => Cow::Owned(ScalarValue::Null),
            }
        }

        fn expand(&self) -> bool {
            self.action.expand()
        }

        fn mark_name(&self) -> Option<Cow<'a, smol_str::SmolStr>> {
            if let legacy::OpType::MarkBegin(legacy::MarkData { name, .. }) = &self.action {
                Some(Cow::Borrowed(name))
            } else {
                None
            }
        }
    }

    impl<'a> convert::OpId<&'a ActorId> for &'a legacy::OpId {
        fn counter(&self) -> u64 {
            legacy::OpId::counter(self)
        }

        fn actor(&self) -> &'a ActorId {
            &self.1
        }
    }
}

impl From<&Change> for crate::ExpandedChange {
    fn from(c: &Change) -> Self {
        let actors = std::iter::once(c.actor_id())
            .chain(c.other_actor_ids().iter())
            .cloned()
            .enumerate()
            .collect::<std::collections::HashMap<_, _>>();
        let operations = c
            .iter_ops()
            .map(|o| crate::legacy::Op {
                action: crate::legacy::OpType::from_parts(crate::legacy::OpTypeParts {
                    action: o.action,
                    value: o.val,
                    expand: o.expand,
                    mark_name: o.mark_name,
                }),
                insert: o.insert,
                key: match o.key {
                    StoredKey::Elem(e) if e.is_head() => {
                        crate::legacy::Key::Seq(crate::legacy::ElementId::Head)
                    }
                    StoredKey::Elem(ElemId(o)) => {
                        crate::legacy::Key::Seq(crate::legacy::ElementId::Id(
                            crate::legacy::OpId::new(o.counter(), actors.get(&o.actor()).unwrap()),
                        ))
                    }
                    StoredKey::Prop(p) => crate::legacy::Key::Map(p),
                },
                //obj: if o.obj.is_root() {
                obj: if let Some(id) = o.obj.id() {
                    crate::legacy::ObjectId::Id(crate::legacy::OpId::new(
                        id.counter(),
                        actors.get(&id.actor()).unwrap(),
                    ))
                } else {
                    crate::legacy::ObjectId::Root
                    /*
                                    } else {
                                        crate::legacy::ObjectId::Id(crate::legacy::OpId::new(
                                            o.obj.opid().counter(),
                                            actors.get(&o.obj.opid().actor()).unwrap(),
                                        ))
                    */
                },
                pred: o
                    .pred
                    .into_iter()
                    .map(|p| crate::legacy::OpId::new(p.counter(), actors.get(&p.actor()).unwrap()))
                    .collect(),
            })
            .collect::<Vec<_>>();
        crate::ExpandedChange {
            operations,
            actor_id: actors.get(&0).unwrap().clone(),
            author: c.author().map(Author::into_owned),
            hash: Some(c.hash()),
            time: c.timestamp(),
            deps: c.deps().to_vec(),
            seq: c.seq(),
            start_op: c.start_op(),
            extra_bytes: c.extra_bytes().to_vec(),
            message: c.message().map(|s| s.to_owned()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Footer {
    Author = 1,
}

/// The footer kind a device's signature over a change is written under. Automerge reads no
/// author from it, so a change of any sequence number can carry one.
const SIGNATURE_FOOTER: u64 = 2;

/// Encode an [`Author`] into an owned byte buffer, if `author` is `Some`.
///
/// # Encoding
///
/// The first byte is the [`Footer::Author`], followed by the length of the
/// [`Author`] bytes, finalized with the [`Author`] bytes themselves.
pub(crate) fn encode_author_footer<'a>(author: &Option<Author<'_>>) -> Cow<'a, [u8]> {
    if let Some(author) = author.as_ref() {
        let mut buf = vec![];
        leb128::write::unsigned(&mut buf, Footer::Author as u64).unwrap();
        leb128::write::unsigned(&mut buf, author.as_bytes().len() as u64).unwrap();
        buf.extend_from_slice(author.as_bytes());
        Cow::Owned(buf)
    } else {
        Cow::Borrowed(&[])
    }
}

/// Decode an [`Author`] from `buff`.
///
/// # Decoding
///
/// Read the footer identifier, expected to be [`Footer::Author`], followed by
/// the expected length of the author bytes. The resulting bytes are the
/// [`Author`].
pub(crate) fn decode_author_footer<'a>(mut buff: &'a [u8]) -> Option<Author<'a>> {
    let id = leb128::read::unsigned(&mut buff).ok()?;
    let len = leb128::read::unsigned(&mut buff).ok()? as usize;
    if id == Footer::Author as u64 && buff.len() >= len {
        Some(Author::from(&buff[0..len]))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_author_footer, encode_author_footer};
    use crate::Author;
    use proptest::prelude::*;

    /// Author byte lengths that cross the leb128 single-byte boundary
    /// (127/128), so the length prefix is sometimes multi-byte.
    fn gen_author() -> impl Strategy<Value = Author<'static>> {
        proptest::collection::vec(any::<u8>(), 0..=300).prop_map(Author::from)
    }

    proptest! {
        // Encoding then decoding an author footer yields exactly the
        // author's bytes: neither the footer id nor the length prefix
        // may leak into the decoded output.
        #[test]
        fn author_footer_roundtrip(author in gen_author()) {
            let encoded = encode_author_footer(&Some(author.clone()));
            let decoded = decode_author_footer(&encoded);
            prop_assert_eq!(decoded, Some(author));
        }
    }
}
