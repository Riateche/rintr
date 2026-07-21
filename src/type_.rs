use {
    crate::{
        PackageId,
        definitions::TypeParameter,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        scope_path::{ScopePath, ScopePathComponent},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{fmt, sync::LazyLock},
    syn::Ident,
};

use itertools::Itertools;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Type {
    Bool,
    Char,
    I8,
    I16,
    I32,
    I64,
    I128,
    U8,
    U16,
    U32,
    U64,
    U128,
    ISize,
    USize,
    F32,
    F64,
    UnstableF128,
    UnstableF16,
    Str,
    Never,
    Slice { item: Box<Type> },
    Unit,
    Enum(EnumType),
    Struct(StructType),
    Fn(Box<FnType>),
    Ref { target: Box<Type> },
    RefMut { target: Box<Type> },
    DeferredDeref { target: Box<Type> },
    GenericParameter(TypeParameter),
}

pub static SEARCHABLE_PLACEHOLDER: LazyLock<Type> = LazyLock::new(|| {
    Type::GenericParameter(TypeParameter::new(
        LANGUAGE_PRELUDE_PACKAGE_ID.root_scope_path(),
        Ident::new("__", Span::call_site()),
        None,
    ))
});

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EnumType {
    enum_scope_path: ScopePath,
    generics: Vec<Type>,
}

impl EnumType {
    pub fn new(enum_scope_path: ScopePath, generics: Vec<Type>) -> Self {
        Self {
            enum_scope_path,
            generics,
        }
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.enum_scope_path
    }

    pub fn generics(&self) -> &[Type] {
        &self.generics
    }

    pub fn to_searchable(&self) -> Self {
        Self {
            enum_scope_path: self.enum_scope_path.clone(),
            generics: self
                .generics
                .iter()
                .map(|_| SEARCHABLE_PLACEHOLDER.clone())
                .collect(),
        }
    }
}

impl fmt::Display for EnumType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.enum_scope_path)?;
        if !self.generics.is_empty() {
            write!(f, "<{}>", self.generics.iter().format(", "))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructType {
    struct_scope_path: ScopePath,
    generics: Vec<Type>,
}

impl StructType {
    pub fn new(struct_scope_path: ScopePath, generics: Vec<Type>) -> Self {
        Self {
            struct_scope_path,
            generics,
        }
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.struct_scope_path
    }

    pub fn generics(&self) -> &[Type] {
        &self.generics
    }

    pub fn to_searchable(&self) -> Self {
        Self {
            struct_scope_path: self.struct_scope_path.clone(),
            generics: self
                .generics
                .iter()
                .map(|_| SEARCHABLE_PLACEHOLDER.clone())
                .collect(),
        }
    }
}

impl fmt::Display for StructType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.struct_scope_path)?;
        if !self.generics.is_empty() {
            write!(f, "<{}>", self.generics.iter().format(", "))?;
        }
        Ok(())
    }
}

impl Type {
    #[expect(dead_code)]
    pub fn new_ref(target: Type) -> Type {
        Type::Ref {
            target: Box::new(target),
        }
    }

    pub fn type_scope_path(&self) -> Option<ScopePath> {
        let scope = match self {
            Type::Enum(t) => t.enum_scope_path.clone(),
            Type::Struct(t) => t.struct_scope_path.clone(),
            Type::Bool => lang_type_scope("bool"),
            Type::Char => lang_type_scope("char"),
            Type::I8 => lang_type_scope("i8"),
            Type::I16 => lang_type_scope("i16"),
            Type::I32 => lang_type_scope("i32"),
            Type::I64 => lang_type_scope("i64"),
            Type::I128 => lang_type_scope("i128"),
            Type::U8 => lang_type_scope("u8"),
            Type::U16 => lang_type_scope("u16"),
            Type::U32 => lang_type_scope("u32"),
            Type::U64 => lang_type_scope("u64"),
            Type::U128 => lang_type_scope("u128"),
            Type::ISize => lang_type_scope("isize"),
            Type::USize => lang_type_scope("usize"),
            Type::F32 => lang_type_scope("f32"),
            Type::F64 => lang_type_scope("f64"),
            Type::UnstableF128 => lang_type_scope("f128"),
            Type::UnstableF16 => lang_type_scope("f16"),
            Type::Str => lang_type_scope("str"),
            Type::GenericParameter(_) => return None,
            Type::Never
            | Type::Unit
            | Type::Slice { .. }
            | Type::Fn(_)
            | Type::Ref { .. }
            | Type::RefMut { .. }
            | Type::DeferredDeref { .. } => return None,
        };
        Some(scope)
    }

    pub fn owner_package(&self) -> &PackageId {
        match self {
            Type::Bool
            | Type::Char
            | Type::I8
            | Type::I16
            | Type::I32
            | Type::I64
            | Type::I128
            | Type::U8
            | Type::U16
            | Type::U32
            | Type::U64
            | Type::U128
            | Type::ISize
            | Type::USize
            | Type::F32
            | Type::F64
            | Type::UnstableF128
            | Type::UnstableF16
            | Type::Str
            | Type::Never
            | Type::Slice { .. }
            | Type::Fn(_)
            | Type::Unit => &LANGUAGE_PRELUDE_PACKAGE_ID,
            Type::Enum(t) => t.enum_scope_path.package_id(),
            Type::Struct(t) => t.struct_scope_path.package_id(),
            Type::Ref { target } | Type::RefMut { target } | Type::DeferredDeref { target } => {
                target.owner_package()
            }
            Type::GenericParameter(param) => param.declaration_scope_path().package_id(),
        }
    }

    pub fn has_type_params(&self) -> bool {
        match self {
            Type::Bool
            | Type::Char
            | Type::I8
            | Type::I16
            | Type::I32
            | Type::I64
            | Type::I128
            | Type::U8
            | Type::U16
            | Type::U32
            | Type::U64
            | Type::U128
            | Type::ISize
            | Type::USize
            | Type::F32
            | Type::F64
            | Type::UnstableF128
            | Type::UnstableF16
            | Type::Str
            | Type::Never
            | Type::Unit => false,
            Type::Slice { item } => item.has_type_params(),
            Type::Enum(enum_type) => enum_type.generics().iter().any(|g| g.has_type_params()),
            Type::Struct(struct_type) => struct_type.generics().iter().any(|g| g.has_type_params()),
            Type::Fn(fn_type) => {
                fn_type.arguments().iter().any(|g| g.has_type_params())
                    || fn_type.return_type().has_type_params()
            }
            Type::Ref { target } => target.has_type_params(),
            Type::RefMut { target } => target.has_type_params(),
            Type::DeferredDeref { target } => target.has_type_params(),
            Type::GenericParameter(_) => true,
        }
    }

    pub fn substitute_params(&self, mapping: &IndexMap<TypeParameter, Type>) -> Type {
        match self {
            Type::Bool
            | Type::Char
            | Type::I8
            | Type::I16
            | Type::I32
            | Type::I64
            | Type::I128
            | Type::U8
            | Type::U16
            | Type::U32
            | Type::U64
            | Type::U128
            | Type::ISize
            | Type::USize
            | Type::F32
            | Type::F64
            | Type::UnstableF128
            | Type::UnstableF16
            | Type::Str
            | Type::Never
            | Type::Unit => self.clone(),
            Type::Slice { item } => Type::Slice {
                item: Box::new(item.substitute_params(mapping)),
            },
            Type::Enum(t) => Type::Enum(EnumType {
                enum_scope_path: t.enum_scope_path.clone(),
                generics: t
                    .generics
                    .iter()
                    .map(|g| g.substitute_params(mapping))
                    .collect(),
            }),
            Type::Struct(t) => Type::Struct(StructType {
                struct_scope_path: t.struct_scope_path.clone(),
                generics: t
                    .generics
                    .iter()
                    .map(|g| g.substitute_params(mapping))
                    .collect(),
            }),
            Type::Fn(fn_type) => Type::Fn(Box::new(fn_type.substitute_params(mapping))),
            Type::Ref { target } => Type::Ref {
                target: Box::new(target.substitute_params(mapping)),
            },
            Type::RefMut { target } => Type::RefMut {
                target: Box::new(target.substitute_params(mapping)),
            },
            Type::DeferredDeref { target } => Type::DeferredDeref {
                target: Box::new(target.substitute_params(mapping)),
            },
            Type::GenericParameter(param) => mapping.get(param).unwrap_or(self).clone(),
        }
    }

    pub fn to_searchable(&self) -> Type {
        match self {
            Type::Bool => Type::Bool,
            Type::Char => Type::Char,
            Type::I8 => Type::I8,
            Type::I16 => Type::I16,
            Type::I32 => Type::I32,
            Type::I64 => Type::I64,
            Type::I128 => Type::I128,
            Type::U8 => Type::U8,
            Type::U16 => Type::U16,
            Type::U32 => Type::U32,
            Type::U64 => Type::U64,
            Type::U128 => Type::U128,
            Type::ISize => Type::ISize,
            Type::USize => Type::USize,
            Type::F32 => Type::F32,
            Type::F64 => Type::F64,
            Type::UnstableF128 => Type::UnstableF128,
            Type::UnstableF16 => Type::UnstableF16,
            Type::Str => Type::Str,
            Type::Never => Type::Never,
            Type::Unit => Type::Unit,
            Type::Slice { item } => Type::Slice {
                item: Box::new(item.to_searchable()),
            },
            Type::Enum(type_) => Type::Enum(type_.to_searchable()),
            Type::Struct(type_) => Type::Struct(type_.to_searchable()),
            Type::Fn(type_) => Type::Fn(Box::new(type_.to_searchable())),
            Type::Ref { target } => Type::Ref {
                target: Box::new(target.to_searchable()),
            },
            Type::RefMut { target } => Type::RefMut {
                target: Box::new(target.to_searchable()),
            },
            Type::DeferredDeref { target } => Type::DeferredDeref {
                target: Box::new(target.to_searchable()),
            },
            Type::GenericParameter(_) => SEARCHABLE_PLACEHOLDER.clone(),
        }
    }

    pub fn is_equal_or_ref_to(&self, other: &Type) -> bool {
        if self == other {
            return true;
        }
        match self {
            Type::Ref { target } => &**target == other,
            Type::RefMut { target } => &**target == other,
            _ => false,
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            Type::Bool => "primitive type `bool`".into(),
            Type::Char => "primitive type `char`".into(),
            Type::I8 => "primitive type `i8`".into(),
            Type::I16 => "primitive type `i16`".into(),
            Type::I32 => "primitive type `i32`".into(),
            Type::I64 => "primitive type `i64`".into(),
            Type::I128 => "primitive type `i128`".into(),
            Type::U8 => "primitive type `u8`".into(),
            Type::U16 => "primitive type `u16`".into(),
            Type::U32 => "primitive type `u32`".into(),
            Type::U64 => "primitive type `u64`".into(),
            Type::U128 => "primitive type `u128`".into(),
            Type::ISize => "primitive type `isize`".into(),
            Type::USize => "primitive type `usize`".into(),
            Type::F32 => "primitive type `f32`".into(),
            Type::F64 => "primitive type `f64`".into(),
            Type::UnstableF128 => "primitive type `f128`".into(),
            Type::UnstableF16 => "primitive type `f16`".into(),
            Type::Str => "primitive type `str`".into(),
            Type::Never => "primitive type `!`".into(),
            Type::Slice { item } => format!("type `[{}]`", item),
            Type::Unit => "type `()`".into(),
            Type::Enum(enum_type) => format!("enum `{}`", enum_type),
            Type::Struct(struct_type) => format!("struct `{}`", struct_type),
            Type::Fn(fn_type) => format!("type `{}`", fn_type),
            Type::Ref { target } => format!("type `&{}`", target),
            Type::RefMut { target } => format!("type `&mut {}`", target),
            Type::DeferredDeref { target } => format!("type `*{}`", target),
            Type::GenericParameter(param) => format!("type parameter `{}`", param.ident()),
        }
    }
}

fn lang_type_scope(name: &str) -> ScopePath {
    ScopePath::new_package_root(LANGUAGE_PRELUDE_PACKAGE_ID.clone()).join(ScopePathComponent::Type(
        Ident::new(name, Span::call_site()),
    ))
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Unit => write!(f, "()"),
            Type::Bool => write!(f, "bool"),
            Type::Enum(t) => write!(f, "{t}"),
            Type::Struct(t) => write!(f, "{t}"),
            Type::Fn(fn_type) => write!(f, "{fn_type}"),
            Type::Char => write!(f, "char"),
            Type::I8 => write!(f, "i8"),
            Type::I16 => write!(f, "i16"),
            Type::I32 => write!(f, "i32"),
            Type::I64 => write!(f, "i64"),
            Type::I128 => write!(f, "i128"),
            Type::U8 => write!(f, "u8"),
            Type::U16 => write!(f, "u16"),
            Type::U32 => write!(f, "u32"),
            Type::U64 => write!(f, "u64"),
            Type::U128 => write!(f, "u128"),
            Type::ISize => write!(f, "isize"),
            Type::USize => write!(f, "usize"),
            Type::F32 => write!(f, "f32"),
            Type::F64 => write!(f, "f64"),
            Type::UnstableF128 => write!(f, "f128"),
            Type::UnstableF16 => write!(f, "f16"),
            Type::Str => write!(f, "str"),
            Type::Never => write!(f, "!"),
            Type::Slice { item } => write!(f, "[{item}]"),
            Type::Ref { target } => write!(f, "&{target}"),
            Type::RefMut { target } => write!(f, "&mut {target}"),
            // TODO: calculate actual type after dereferencing instead
            Type::DeferredDeref { target } => write!(f, "*{target}"),
            Type::GenericParameter(param) => write!(f, "{}", param.ident()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FnType {
    arguments: Vec<Type>,
    return_type: Type,
}

impl FnType {
    pub fn new(arguments: Vec<Type>, return_type: Type) -> Self {
        Self {
            arguments,
            return_type,
        }
    }

    pub fn arguments(&self) -> &[Type] {
        &self.arguments
    }

    pub fn return_type(&self) -> &Type {
        &self.return_type
    }

    pub fn substitute_params(&self, mapping: &IndexMap<TypeParameter, Type>) -> Self {
        Self {
            arguments: self
                .arguments
                .iter()
                .map(|arg| arg.substitute_params(mapping))
                .collect(),
            return_type: self.return_type.substitute_params(mapping),
        }
    }

    pub fn to_searchable(&self) -> Self {
        Self {
            arguments: self
                .arguments
                .iter()
                .map(|arg| arg.to_searchable())
                .collect(),
            return_type: self.return_type.to_searchable(),
        }
    }
}

impl fmt::Display for FnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.return_type == Type::Unit {
            write!(f, "fn({})", self.arguments.iter().format(", "))
        } else {
            write!(
                f,
                "fn({}) -> {}",
                self.arguments.iter().format(", "),
                self.return_type
            )
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeHint {
    Exact(Type),
    Likely(Type),
    Infer,
}

impl TypeHint {
    pub fn map_type(&self, f: impl FnOnce(&Type) -> Option<Type>) -> TypeHint {
        match self {
            TypeHint::Exact(t) => match f(t) {
                Some(t) => TypeHint::Exact(t),
                None => TypeHint::Infer,
            },
            TypeHint::Likely(t) => match f(t) {
                Some(t) => TypeHint::Exact(t),
                None => TypeHint::Infer,
            },
            TypeHint::Infer => TypeHint::Infer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_fn_type() {
        let fn_type = FnType {
            arguments: vec![Type::U32, Type::Bool],
            return_type: Type::Unit,
        };
        assert_eq!(fn_type.to_string(), "fn(u32, bool)");

        let fn_type = FnType {
            arguments: vec![Type::Bool],
            return_type: Type::U32,
        };
        assert_eq!(fn_type.to_string(), "fn(bool) -> u32");
    }
}
