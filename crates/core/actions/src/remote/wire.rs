//! Shared macros and serde helpers for JSON remote-action contracts.

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes by reference"
)]
pub(crate) const fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes by reference"
)]
pub(crate) const fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

pub(crate) const fn default_true() -> bool {
    true
}

macro_rules! remote_target {
    ($provider:expr, $resource:expr) => {
        pub const PROVIDER: &str = $provider;
        pub const RESOURCE: &str = $resource;
        #[must_use]
        pub fn target(action: &str) -> crate::remote::RemoteActionTarget {
            crate::remote::RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: crate::api::ActionAddress::new(RESOURCE, action),
            }
        }
    };
}

macro_rules! __wire_fields {
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* }) => {
        $(#[$meta])*
        pub struct $name { $($acc)* }
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } @opt $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub $f: $t,
        } $($($rest)*)?);
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } @vec $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub $f: $t,
        } $($($rest)*)?);
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } @str $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            #[serde(default, skip_serializing_if = "String::is_empty")]
            pub $f: $t,
        } $($($rest)*)?);
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } @def $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            #[serde(default)]
            pub $f: $t,
        } $($($rest)*)?);
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } @flag $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            pub $f: $t,
        } $($($rest)*)?);
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } @nz32 $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            #[serde(default, skip_serializing_if = "crate::remote::wire::is_zero_u32")]
            pub $f: $t,
        } $($($rest)*)?);
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } @nz64 $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            #[serde(default, skip_serializing_if = "crate::remote::wire::is_zero_u64")]
            pub $f: $t,
        } $($($rest)*)?);
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } $(#[$fa:meta])+ $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            $(#[$fa])*
            pub $f: $t,
        } $($($rest)*)?);
    };
    ($(#[$meta:meta])* $name:ident { $($acc:tt)* } $f:ident : $t:ty $(, $($rest:tt)*)?) => {
        __wire_fields!($(#[$meta])* $name {
            $($acc)*
            pub $f: $t,
        } $($($rest)*)?);
    };
}

macro_rules! wire_structs {
    () => {};
    ($(#[$extra:meta])* camel $name:ident { $($body:tt)* } $($rest:tt)*) => {
        __wire_fields!(
            #[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            $(#[$extra])*
            $name {} $($body)*
        );
        wire_structs!($($rest)*);
    };
    ($(#[$extra:meta])* camel_def $name:ident { $($body:tt)* } $($rest:tt)*) => {
        __wire_fields!(
            #[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
            #[serde(default, rename_all = "camelCase")]
            $(#[$extra])*
            $name {} $($body)*
        );
        wire_structs!($($rest)*);
    };
    ($(#[$extra:meta])* camel_strict $name:ident { $($body:tt)* } $($rest:tt)*) => {
        __wire_fields!(
            #[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            $(#[$extra])*
            $name {} $($body)*
        );
        wire_structs!($($rest)*);
    };
    ($(#[$extra:meta])* camel_strict_copy $name:ident { $($body:tt)* } $($rest:tt)*) => {
        __wire_fields!(
            #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            $(#[$extra])*
            $name {} $($body)*
        );
        wire_structs!($($rest)*);
    };
    ($(#[$extra:meta])* camel_strict_raw $name:ident { $($body:tt)* } $($rest:tt)*) => {
        __wire_fields!(
            #[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            $(#[$extra])*
            $name {} $($body)*
        );
        wire_structs!($($rest)*);
    };
    ($(#[$extra:meta])* camel_partial $name:ident { $($body:tt)* } $($rest:tt)*) => {
        __wire_fields!(
            #[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            $(#[$extra])*
            $name {} $($body)*
        );
        wire_structs!($($rest)*);
    };
}
