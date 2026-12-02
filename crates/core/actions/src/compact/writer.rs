//! The message form written as a value serializes ([`super::encode_from`]): each value as
//! `serde_json`'s value serializer makes it, and that value as [`super::encode`] writes it,
//! with no JSON value built on the way.

use std::collections::HashMap;

use serde::Serialize;
use serde::ser::Impossible;
use serde_json::Value;

use super::{DIGITS, hex_bits, low_bits, uuid_bits, word_index};

/// Writes a value's message form.
#[derive(Default)]
pub(super) struct Writer {
    pub(super) out: Vec<u8>,
    /// Each string written with `s`, `U` or `H`, by the number an `r` names it again with.
    strings: HashMap<Box<str>, u64>,
}

/// Why a value has no message form: what `serde_json::to_value` refuses.
#[derive(Debug)]
pub(super) struct Unwritable(String);

impl std::fmt::Display for Unwritable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Unwritable {}

impl serde::ser::Error for Unwritable {
    fn custom<T: std::fmt::Display>(message: T) -> Self {
        Self(message.to_string())
    }
}

fn unwritable(error: impl std::fmt::Display) -> Unwritable {
    Unwritable(error.to_string())
}

/// The name `serde_json` serializes a raw JSON text under: a struct of one field, the text.
/// Its value is the text, read.
const RAW_VALUE: &str = "$serde_json::private::RawValue";

impl Writer {
    fn number(&mut self, mut n: u64) {
        while n >= 0x40 {
            self.out.push(0x40 | low_bits(n));
            n >>= 6;
        }
        self.out.push(low_bits(n));
    }

    fn unsigned(&mut self, n: u64) {
        self.out.push(b'u');
        self.number(n);
    }

    fn signed(&mut self, n: i64) {
        if let Ok(n) = u64::try_from(n) {
            self.unsigned(n);
        } else {
            self.out.push(b'i');
            self.number(!n.cast_unsigned());
        }
    }

    /// A float as a JSON value holds it: as its text, or null where JSON has no number for it.
    fn float(&mut self, value: &Value) {
        if let Value::Number(number) = value {
            let text = number.to_string();
            self.out.push(b'd');
            self.number(text.len() as u64);
            self.out.extend_from_slice(text.as_bytes());
        } else {
            self.out.push(b'n');
        }
    }

    fn string(&mut self, text: &str) {
        if let Some(word) = word_index(text) {
            self.out.push(b'k');
            self.number(word);
            return;
        }
        if let Some(&earlier) = self.strings.get(text) {
            self.out.push(b'r');
            self.number(earlier);
            return;
        }
        if let Some(bits) = uuid_bits(text) {
            self.out.push(b'U');
            self.digits(bits);
        } else if let Some(bits) = hex_bits(text) {
            self.out.push(b'H');
            self.digits(bits);
        } else {
            self.out.push(b's');
            self.number(text.len() as u64);
            self.out.extend_from_slice(text.as_bytes());
        }
        let id = self.strings.len() as u64;
        self.strings.insert(text.into(), id);
    }

    fn digits(&mut self, mut bits: u128) {
        for _ in 0..DIGITS {
            self.out.push(b'0'.wrapping_add(low_bits(bits)));
            bits >>= 6;
        }
    }

    /// Open an array (`[`) or an object (`{`): its length is written where it opened once its
    /// items are ([`Compound::close`]).
    fn open(&mut self, tag: u8) -> Compound<'_> {
        self.out.push(tag);
        let at = self.out.len();
        Compound {
            writer: self,
            at,
            items: 0,
            raw: false,
        }
    }

    /// An object of the one key `variant`, its value written next: an enum's variant with what
    /// it holds.
    fn variant(&mut self, variant: &str) {
        self.out.push(b'{');
        self.number(1);
        self.string(variant);
    }
}

/// An array or an object being written into a [`Writer`].
pub(super) struct Compound<'a> {
    writer: &'a mut Writer,
    /// Where its length goes.
    at: usize,
    items: u64,
    /// Whether it is a raw JSON text's struct, written as the value the text reads as.
    raw: bool,
}

impl Compound<'_> {
    fn item<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Unwritable> {
        self.items = self.items.saturating_add(1);
        value.serialize(&mut *self.writer)
    }

    fn field<T: Serialize + ?Sized>(&mut self, key: &str, value: &T) -> Result<(), Unwritable> {
        self.items = self.items.saturating_add(1);
        self.writer.string(key);
        value.serialize(&mut *self.writer)
    }

    /// Write the length where the compound opened, now its items are written.
    fn close(self) {
        if self.raw {
            return;
        }
        let out = &mut self.writer.out;
        let written = out.len();
        let mut n = self.items;
        while n >= 0x40 {
            out.push(0x40 | low_bits(n));
            n >>= 6;
        }
        out.push(low_bits(n));
        let length: Vec<u8> = out.drain(written..).collect();
        out.splice(self.at..self.at, length);
    }
}

impl<'a> serde::Serializer for &'a mut Writer {
    type Ok = ();
    type Error = Unwritable;
    type SerializeSeq = Compound<'a>;
    type SerializeTuple = Compound<'a>;
    type SerializeTupleStruct = Compound<'a>;
    type SerializeTupleVariant = Compound<'a>;
    type SerializeMap = Compound<'a>;
    type SerializeStruct = Compound<'a>;
    type SerializeStructVariant = Compound<'a>;

    fn serialize_bool(self, value: bool) -> Result<(), Unwritable> {
        self.out.push(if value { b't' } else { b'f' });
        Ok(())
    }

    fn serialize_i8(self, value: i8) -> Result<(), Unwritable> {
        self.signed(value.into());
        Ok(())
    }

    fn serialize_i16(self, value: i16) -> Result<(), Unwritable> {
        self.signed(value.into());
        Ok(())
    }

    fn serialize_i32(self, value: i32) -> Result<(), Unwritable> {
        self.signed(value.into());
        Ok(())
    }

    fn serialize_i64(self, value: i64) -> Result<(), Unwritable> {
        self.signed(value);
        Ok(())
    }

    fn serialize_i128(self, value: i128) -> Result<(), Unwritable> {
        if let Ok(value) = u64::try_from(value) {
            self.unsigned(value);
        } else {
            self.signed(i64::try_from(value).map_err(unwritable)?);
        }
        Ok(())
    }

    fn serialize_u8(self, value: u8) -> Result<(), Unwritable> {
        self.unsigned(value.into());
        Ok(())
    }

    fn serialize_u16(self, value: u16) -> Result<(), Unwritable> {
        self.unsigned(value.into());
        Ok(())
    }

    fn serialize_u32(self, value: u32) -> Result<(), Unwritable> {
        self.unsigned(value.into());
        Ok(())
    }

    fn serialize_u64(self, value: u64) -> Result<(), Unwritable> {
        self.unsigned(value);
        Ok(())
    }

    fn serialize_u128(self, value: u128) -> Result<(), Unwritable> {
        self.unsigned(u64::try_from(value).map_err(unwritable)?);
        Ok(())
    }

    fn serialize_f32(self, value: f32) -> Result<(), Unwritable> {
        self.float(&Value::from(value));
        Ok(())
    }

    fn serialize_f64(self, value: f64) -> Result<(), Unwritable> {
        self.float(&Value::from(value));
        Ok(())
    }

    fn serialize_char(self, value: char) -> Result<(), Unwritable> {
        self.string(value.encode_utf8(&mut [0; 4]));
        Ok(())
    }

    fn serialize_str(self, value: &str) -> Result<(), Unwritable> {
        self.string(value);
        Ok(())
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<(), Unwritable> {
        self.out.push(b'[');
        self.number(value.len() as u64);
        for byte in value {
            self.unsigned((*byte).into());
        }
        Ok(())
    }

    fn serialize_none(self) -> Result<(), Unwritable> {
        self.out.push(b'n');
        Ok(())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Unwritable> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Unwritable> {
        self.out.push(b'n');
        Ok(())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Unwritable> {
        self.out.push(b'n');
        Ok(())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<(), Unwritable> {
        self.string(variant);
        Ok(())
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), Unwritable> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Unwritable> {
        self.variant(variant);
        value.serialize(self)
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Compound<'a>, Unwritable> {
        Ok(self.open(b'['))
    }

    fn serialize_tuple(self, _len: usize) -> Result<Compound<'a>, Unwritable> {
        Ok(self.open(b'['))
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Compound<'a>, Unwritable> {
        Ok(self.open(b'['))
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Compound<'a>, Unwritable> {
        self.variant(variant);
        Ok(self.open(b'['))
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Compound<'a>, Unwritable> {
        Ok(self.open(b'{'))
    }

    fn serialize_struct(self, name: &'static str, _len: usize) -> Result<Compound<'a>, Unwritable> {
        if name == RAW_VALUE {
            let at = self.out.len();
            return Ok(Compound {
                writer: self,
                at,
                items: 0,
                raw: true,
            });
        }
        Ok(self.open(b'{'))
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Compound<'a>, Unwritable> {
        self.variant(variant);
        Ok(self.open(b'{'))
    }
}

impl serde::ser::SerializeSeq for Compound<'_> {
    type Ok = ();
    type Error = Unwritable;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Unwritable> {
        self.item(value)
    }

    fn end(self) -> Result<(), Unwritable> {
        self.close();
        Ok(())
    }
}

impl serde::ser::SerializeTuple for Compound<'_> {
    type Ok = ();
    type Error = Unwritable;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Unwritable> {
        self.item(value)
    }

    fn end(self) -> Result<(), Unwritable> {
        self.close();
        Ok(())
    }
}

impl serde::ser::SerializeTupleStruct for Compound<'_> {
    type Ok = ();
    type Error = Unwritable;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Unwritable> {
        self.item(value)
    }

    fn end(self) -> Result<(), Unwritable> {
        self.close();
        Ok(())
    }
}

impl serde::ser::SerializeTupleVariant for Compound<'_> {
    type Ok = ();
    type Error = Unwritable;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Unwritable> {
        self.item(value)
    }

    fn end(self) -> Result<(), Unwritable> {
        self.close();
        Ok(())
    }
}

impl serde::ser::SerializeMap for Compound<'_> {
    type Ok = ();
    type Error = Unwritable;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Unwritable> {
        self.items = self.items.saturating_add(1);
        let key = key.serialize(KeyText)?;
        self.writer.string(&key);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Unwritable> {
        value.serialize(&mut *self.writer)
    }

    fn end(self) -> Result<(), Unwritable> {
        self.close();
        Ok(())
    }
}

impl serde::ser::SerializeStruct for Compound<'_> {
    type Ok = ();
    type Error = Unwritable;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Unwritable> {
        if self.raw {
            // The text, read as `to_value` reads it, then written as that value.
            let Value::String(text) = serde_json::to_value(value).map_err(unwritable)? else {
                return Err(Unwritable("a raw JSON value holds no text".to_owned()));
            };
            let value: Value = serde_json::from_str(&text).map_err(unwritable)?;
            return value.serialize(&mut *self.writer);
        }
        self.field(key, value)
    }

    fn end(self) -> Result<(), Unwritable> {
        self.close();
        Ok(())
    }
}

impl serde::ser::SerializeStructVariant for Compound<'_> {
    type Ok = ();
    type Error = Unwritable;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Unwritable> {
        self.field(key, value)
    }

    fn end(self) -> Result<(), Unwritable> {
        self.close();
        Ok(())
    }
}

/// A map key as the text a JSON object keys it by, as `serde_json` makes one: a string as it is,
/// a number or a boolean as its JSON text, a unit variant as its name; anything else is no key.
struct KeyText;

fn no_key() -> Unwritable {
    Unwritable("key must be a string".to_owned())
}

/// A float key's JSON text: a key holds only a finite one.
fn float_key(value: &(impl Serialize + Copy), finite: bool) -> Result<String, Unwritable> {
    if !finite {
        return Err(no_key());
    }
    serde_json::to_string(value).map_err(unwritable)
}

impl serde::Serializer for KeyText {
    type Ok = String;
    type Error = Unwritable;
    type SerializeSeq = Impossible<String, Unwritable>;
    type SerializeTuple = Impossible<String, Unwritable>;
    type SerializeTupleStruct = Impossible<String, Unwritable>;
    type SerializeTupleVariant = Impossible<String, Unwritable>;
    type SerializeMap = Impossible<String, Unwritable>;
    type SerializeStruct = Impossible<String, Unwritable>;
    type SerializeStructVariant = Impossible<String, Unwritable>;

    fn serialize_bool(self, value: bool) -> Result<String, Unwritable> {
        Ok(if value { "true" } else { "false" }.to_owned())
    }

    fn serialize_i8(self, value: i8) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_i16(self, value: i16) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_i32(self, value: i32) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_i64(self, value: i64) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_i128(self, value: i128) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_u8(self, value: u8) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_u16(self, value: u16) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_u32(self, value: u32) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_u64(self, value: u64) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_u128(self, value: u128) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_f32(self, value: f32) -> Result<String, Unwritable> {
        float_key(&value, value.is_finite())
    }

    fn serialize_f64(self, value: f64) -> Result<String, Unwritable> {
        float_key(&value, value.is_finite())
    }

    fn serialize_char(self, value: char) -> Result<String, Unwritable> {
        Ok(value.to_string())
    }

    fn serialize_str(self, value: &str) -> Result<String, Unwritable> {
        Ok(value.to_owned())
    }

    fn serialize_bytes(self, _value: &[u8]) -> Result<String, Unwritable> {
        Err(no_key())
    }

    fn serialize_none(self) -> Result<String, Unwritable> {
        Err(no_key())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, _value: &T) -> Result<String, Unwritable> {
        Err(no_key())
    }

    fn serialize_unit(self) -> Result<String, Unwritable> {
        Err(no_key())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<String, Unwritable> {
        Err(no_key())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<String, Unwritable> {
        Ok(variant.to_owned())
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<String, Unwritable> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<String, Unwritable> {
        Err(no_key())
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Unwritable> {
        Err(no_key())
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Unwritable> {
        Err(no_key())
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Unwritable> {
        Err(no_key())
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Unwritable> {
        Err(no_key())
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Unwritable> {
        Err(no_key())
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Unwritable> {
        Err(no_key())
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Unwritable> {
        Err(no_key())
    }
}
