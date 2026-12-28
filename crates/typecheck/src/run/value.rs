//! The values a program holds while it runs.

use std::fmt;
use std::sync::Arc;

use i256::I256;

/// Which nominal type a record is built from, named by where it was declared so that every
/// module agrees on it (layout numbers are per module). A case of a generic union is one per
/// argument (`Maybe(Maybe(Point))` holds its own `.None` and `Maybe(Point).None`), so its
/// arguments, spelled out, are part of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Tag {
    pub home: Arc<str>,
    pub name: Arc<str>,
    /// The concrete arguments of a case of a generic union; empty for any other record.
    pub instance: Arc<str>,
}

impl Tag {
    /// The name a program writes: a member of a sum is declared `Sum.Member` but written
    /// `Member`.
    pub fn short(&self) -> &str {
        self.name.rsplit('.').next().unwrap_or(&self.name)
    }

    /// The sum a member belongs to, when this tag is a sum member.
    pub fn sum(&self) -> Option<&str> {
        self.name.rsplit_once('.').map(|(sum, _)| sum)
    }
}

/// A value of a Gin program. `T` tells records apart: a [`Tag`] in a whole program, a layout
/// number while a module is being checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value<T = Tag> {
    Unit,
    /// An exact integer. The checker proves every integer inside its domain.
    Integer(I256),
    /// A record, a member of a sum (its payload is its fields), or a named domain (one field).
    Record {
        tag: T,
        fields: Vec<Value<T>>,
    },
    /// An array the compiler holds: its elements in order, shared until one holder writes.
    Array(Arc<Vec<Value<T>>>),
}

impl<T> Value<T> {
    /// Whether this is `array` itself, or a value with it inside.
    pub(super) fn holds(&self, array: &Arc<Vec<Self>>) -> bool {
        match self {
            Self::Unit | Self::Integer(_) => false,
            Self::Record { fields, .. } => fields.iter().any(|field| field.holds(array)),
            Self::Array(elements) => {
                Arc::ptr_eq(elements, array)
                    || (!matches!(elements.first(), None | Some(Self::Integer(_)))
                        && elements.iter().any(|element| element.holds(array)))
            }
        }
    }

    pub fn integer(value: i128) -> Self {
        Self::Integer(I256::from(value))
    }

    /// The integer inside, when this is one.
    pub fn as_integer(&self) -> Option<I256> {
        match self {
            Self::Integer(value) => Some(*value),
            _ => None,
        }
    }

    /// The numbers of an array of them, a named number as the number it holds.
    pub(super) fn numbers(&self) -> Option<Vec<I256>> {
        let Self::Array(elements) = self else {
            return None;
        };
        let number = |element: &Self| match element {
            Self::Integer(value) => Some(*value),
            Self::Record { fields, .. } => match fields.as_slice() {
                [Self::Integer(value)] => Some(*value),
                _ => None,
            },
            _ => None,
        };
        elements.iter().map(number).collect()
    }

    /// The value as a program writes it when it is a number or the bytes of a short text, else
    /// `…`.
    pub(super) fn brief(&self) -> String {
        if let Self::Integer(value) = self {
            return value.to_string();
        }
        let text = || {
            let numbers = self.numbers()?;
            let bytes = numbers
                .iter()
                .map(|number| u8::try_from(number.as_i128()).ok());
            let text = String::from_utf8(bytes.collect::<Option<Vec<u8>>>()?).ok()?;
            let shown = text.chars().count() <= BRIEF_MAX && !text.contains(char::is_control);
            shown.then(|| format!("'{text}'"))
        };
        text().unwrap_or_else(|| "…".to_owned())
    }
}

/// The longest text a message quotes.
const BRIEF_MAX: usize = 60;

impl fmt::Display for Value {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unit => write!(out, "()"),
            Self::Integer(value) => write!(out, "{value}"),
            Self::Record { tag, fields } if fields.is_empty() => write!(out, "{}", tag.short()),
            Self::Record { tag, fields } => {
                write!(out, "{}(", tag.short())?;
                for (position, field) in fields.iter().enumerate() {
                    if position > 0 {
                        write!(out, ", ")?;
                    }
                    write!(out, "{field}")?;
                }
                write!(out, ")")
            }
            Self::Array(elements) => {
                write!(out, "[")?;
                for (position, element) in elements.iter().enumerate() {
                    if position > 0 {
                        write!(out, ", ")?;
                    }
                    write!(out, "{element}")?;
                }
                write!(out, "]")
            }
        }
    }
}
