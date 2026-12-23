//! Copy-on-write storage for JT- values.
//!
//! The language copies values, so two names never share a mutation. Cloning a
//! handle is cheap; the first write after a clone copies the data.

use std::sync::Arc;

macro_rules! shared {
    ($name:ident, $inner:ty, $target:ty) => {
        #[derive(Clone, Debug, Default)]
        pub struct $name(Arc<$inner>);

        impl $name {
            pub fn make_mut(&mut self) -> &mut $inner {
                Arc::make_mut(&mut self.0)
            }
        }

        impl std::ops::Deref for $name {
            type Target = $target;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.0 == other.0
            }
        }

        impl Eq for $name {}

        impl From<$inner> for $name {
            fn from(value: $inner) -> Self {
                Self(Arc::new(value))
            }
        }
    };
}

macro_rules! shared_seq {
    ($name:ident, $item:ty) => {
        impl FromIterator<$item> for $name {
            fn from_iter<I: IntoIterator<Item = $item>>(iter: I) -> Self {
                Self(Arc::new(iter.into_iter().collect()))
            }
        }

        impl<'a> IntoIterator for &'a $name {
            type Item = &'a $item;
            type IntoIter = std::slice::Iter<'a, $item>;

            fn into_iter(self) -> Self::IntoIter {
                self.iter()
            }
        }

        impl IntoIterator for $name {
            type Item = $item;
            type IntoIter = std::vec::IntoIter<$item>;

            fn into_iter(self) -> Self::IntoIter {
                match Arc::try_unwrap(self.0) {
                    Ok(items) => items.into_iter(),
                    Err(shared) => shared.as_ref().clone().into_iter(),
                }
            }
        }
    };
}

shared_seq!(List, super::Value);
shared_seq!(Items, super::Value);
shared_seq!(Members, super::Value);
shared_seq!(Fields, (String, super::Value));
shared_seq!(Table, (super::Value, super::Value));
shared_seq!(Blob, u8);

impl FromIterator<char> for Text {
    fn from_iter<I: IntoIterator<Item = char>>(iter: I) -> Self {
        Self(Arc::new(iter.into_iter().collect()))
    }
}

impl<'a> FromIterator<&'a char> for Text {
    fn from_iter<I: IntoIterator<Item = &'a char>>(iter: I) -> Self {
        Self(Arc::new(iter.into_iter().copied().collect()))
    }
}

impl AsRef<std::ffi::OsStr> for Text {
    fn as_ref(&self) -> &std::ffi::OsStr {
        std::ffi::OsStr::new(&**self)
    }
}

shared!(Text, String, str);
shared!(List, Vec<super::Value>, [super::Value]);
shared!(
    Fields,
    Vec<(String, super::Value)>,
    [(String, super::Value)]
);
shared!(Items, Vec<super::Value>, [super::Value]);
shared!(
    Table,
    Vec<(super::Value, super::Value)>,
    [(super::Value, super::Value)]
);
shared!(Blob, Vec<u8>, [u8]);
shared!(Members, Vec<super::Value>, [super::Value]);

impl Text {
    pub fn push_str(&mut self, text: &str) {
        self.make_mut().push_str(text);
    }

    pub fn push(&mut self, ch: char) {
        self.make_mut().push(ch);
    }
}

impl From<&str> for Text {
    fn from(value: &str) -> Self {
        Self(Arc::new(value.to_string()))
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        &**self == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        &**self == *other
    }
}

impl PartialEq<String> for Text {
    fn eq(&self, other: &String) -> bool {
        &**self == other
    }
}

impl PartialEq<Text> for str {
    fn eq(&self, other: &Text) -> bool {
        self == &**other
    }
}

impl PartialEq<Text> for String {
    fn eq(&self, other: &Text) -> bool {
        self == &**other
    }
}

impl PartialOrd for Text {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Text {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (**self).cmp(&**other)
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self
    }
}

impl AsRef<[u8]> for Text {
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl std::borrow::Borrow<str> for Text {
    fn borrow(&self) -> &str {
        self
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self)
    }
}

impl List {
    pub fn push(&mut self, value: super::Value) {
        self.make_mut().push(value);
    }

    pub fn pop(&mut self) -> Option<super::Value> {
        self.make_mut().pop()
    }
}

impl Fields {
    pub fn push(&mut self, field: (String, super::Value)) {
        self.make_mut().push(field);
    }
}

impl Items {
    pub fn push(&mut self, value: super::Value) {
        self.make_mut().push(value);
    }

    pub fn pop(&mut self) -> Option<super::Value> {
        self.make_mut().pop()
    }
}

impl Blob {
    pub fn push(&mut self, byte: u8) {
        self.make_mut().push(byte);
    }
}

impl Table {
    pub fn push(&mut self, pair: (super::Value, super::Value)) {
        self.make_mut().push(pair);
    }
}

impl Members {
    pub fn push(&mut self, value: super::Value) {
        self.make_mut().push(value);
    }
}
