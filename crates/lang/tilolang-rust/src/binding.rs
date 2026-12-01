//! What `#[tilolang_rust::package]` writes its actions with: the resources and arguments an
//! action's call hands over, read into Rust values, and the fields it changed, answered as the
//! package's tilolang writes them back.
//!
//! An action's call is JSON `[<param>, ...]`: a resource as the array of its fields' values in the
//! order its type declares them, an argument as its value. The answer is an object naming each
//! field the action changed (`"t.count"`) with its new value as JSON text, which the package's
//! tilolang decodes as the field's type and writes to the store.

use serde_json::{Map, Value as Json};

/// A value a resource's field or an action's argument holds, as tilolang writes it in JSON: a
/// whole number, a number, a flag, text, and lists and options of them.
pub trait Value: Sized {
    /// The value `json` holds.
    ///
    /// # Errors
    ///
    /// `json` is no value of this type.
    fn from_json(json: &Json) -> Result<Self, String>;

    /// The value as JSON.
    fn to_json(&self) -> Json;
}

macro_rules! whole {
    ($($ty:ty),*) => {$(
        impl Value for $ty {
            fn from_json(json: &Json) -> Result<Self, String> {
                json.as_i64()
                    .and_then(|whole| <$ty>::try_from(whole).ok())
                    .ok_or_else(|| format!("{json} is no {}", stringify!($ty)))
            }

            fn to_json(&self) -> Json {
                Json::from(*self)
            }
        }
    )*};
}

whole!(i64, i32, i16, i8, u32, u16, u8);

impl Value for f64 {
    fn from_json(json: &Json) -> Result<Self, String> {
        json.as_f64().ok_or_else(|| format!("{json} is no number"))
    }

    fn to_json(&self) -> Json {
        Json::from(*self)
    }
}

impl Value for f32 {
    fn from_json(json: &Json) -> Result<Self, String> {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a field declared f32 keeps the precision it declares"
        )]
        json.as_f64()
            .map(|number| number as Self)
            .ok_or_else(|| format!("{json} is no number"))
    }

    fn to_json(&self) -> Json {
        Json::from(*self)
    }
}

impl Value for bool {
    fn from_json(json: &Json) -> Result<Self, String> {
        json.as_bool().ok_or_else(|| format!("{json} is no flag"))
    }

    fn to_json(&self) -> Json {
        Json::Bool(*self)
    }
}

impl Value for String {
    fn from_json(json: &Json) -> Result<Self, String> {
        json.as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{json} is no text"))
    }

    fn to_json(&self) -> Json {
        Json::String(self.clone())
    }
}

impl<T: Value> Value for Vec<T> {
    fn from_json(json: &Json) -> Result<Self, String> {
        json.as_array()
            .ok_or_else(|| format!("{json} is no list"))?
            .iter()
            .map(T::from_json)
            .collect()
    }

    fn to_json(&self) -> Json {
        Json::Array(self.iter().map(Value::to_json).collect())
    }
}

impl<T: Value> Value for Option<T> {
    fn from_json(json: &Json) -> Result<Self, String> {
        match json {
            Json::Null => Ok(None),
            held => T::from_json(held).map(Some),
        }
    }

    fn to_json(&self) -> Json {
        self.as_ref().map_or(Json::Null, Value::to_json)
    }
}

/// A resource type of the package, as `#[resource]` declares it: read from its fields' values,
/// and answering which of them an action changed.
pub trait Resource: Sized {
    /// The resource whose fields hold `fields`, in the order the type declares them.
    ///
    /// # Errors
    ///
    /// A field holds no value of its type.
    fn read(fields: &[Json]) -> Result<Self, String>;

    /// Add each field that is no longer what `before` held to `into`, as `param`'s.
    fn changed(&self, before: &[Json], into: &mut Changes, param: &str);
}

/// The field `name`, the `at`th of `fields`. A field the call did not hand over reads as `null`,
/// which an option reads as none.
///
/// # Errors
///
/// It holds no value of its type.
pub fn field<T: Value>(fields: &[Json], at: usize, name: &str) -> Result<T, String> {
    T::from_json(fields.get(at).unwrap_or(&Json::Null)).map_err(|why| format!("`{name}`: {why}"))
}

/// The resources and arguments of an action's call.
pub struct Args(Vec<Json>);

impl Args {
    /// The call's input.
    ///
    /// # Errors
    ///
    /// It is no JSON array.
    pub fn read(input: &str) -> Result<Self, String> {
        match serde_json::from_str(input) {
            Ok(Json::Array(args)) => Ok(Self(args)),
            Ok(_) => Err("the call's input is no list".to_owned()),
            Err(why) => Err(format!("the call's input is no JSON: {why}")),
        }
    }

    /// The fields of the resource the call hands over `at`.
    #[must_use]
    pub fn fields(&self, at: usize) -> &[Json] {
        self.0
            .get(at)
            .and_then(Json::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// The resource the call hands over `at`, the parameter `name`.
    ///
    /// # Errors
    ///
    /// One of its fields holds no value of its type.
    pub fn resource<R: Resource>(&self, at: usize, name: &str) -> Result<R, String> {
        R::read(self.fields(at)).map_err(|why| format!("`{name}`: {why}"))
    }

    /// The argument the call hands over `at`, the parameter `name`.
    ///
    /// # Errors
    ///
    /// It is no value of its type.
    pub fn value<T: Value>(&self, at: usize, name: &str) -> Result<T, String> {
        field(&self.0, at, name)
    }
}

/// The fields an action changed, each as `"<param>.<field>"` and its new value as JSON text.
#[derive(Debug, Default)]
pub struct Changes(Map<String, Json>);

impl Changes {
    /// Add `param.name` when `now` is no longer what `before` held.
    pub fn field<T: Value>(&mut self, param: &str, name: &str, before: Option<&Json>, now: &T) {
        let now = now.to_json();
        if before != Some(&now) {
            self.0
                .insert(format!("{param}.{name}"), Json::String(now.to_string()));
        }
    }

    /// The answer, as the package's tilolang reads it.
    #[must_use]
    pub fn text(self) -> String {
        Json::Object(self.0).to_string()
    }
}
