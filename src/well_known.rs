use {
    crate::{
        ErrorLevel, Result,
        context::LoadContext,
        definitions::TraitPath,
        ensure,
        parser::parse_tokens,
        scope_path::{ScopePath, ScopePathComponent},
    },
    std::sync::LazyLock,
};

fn type_(path: &str) -> ScopePath {
    let tokens = parse_tokens("<built-in>", path).expect("invalid path");
    let mut path: syn::Path = syn::parse2(tokens).expect("invalid path");
    let last = path.segments.pop().expect("empty path");

    assert!(last.arguments.is_empty(), "unsupported path arguments");
    ScopePath::parse_std_module_path_from_syn(&path)
        .unwrap()
        .join(ScopePathComponent::Type(last.ident))
}

fn trait_(path: &str) -> TraitPath {
    let tokens = parse_tokens("<built-in>", path).expect("invalid path");
    let mut path: syn::Path = syn::parse2(tokens).expect("invalid path");
    let last = path.segments.pop().expect("empty path");

    assert!(last.arguments.is_empty(), "unsupported path arguments");

    TraitPath {
        parent_scope_path: ScopePath::parse_std_module_path_from_syn(&path).unwrap(),
        ident: last.ident.clone(),
    }
}

pub static WELL_KNOWN: LazyLock<WellKnown> = LazyLock::new(WellKnown::new);

pub struct WellKnown {
    pub traits: WellKnownTraits,
    pub types: WellKnownTypes,
}

impl WellKnown {
    pub fn new() -> Self {
        Self {
            traits: WellKnownTraits::new(),
            types: WellKnownTypes::new(),
        }
    }

    /// Check that every path in [`WELL_KNOWN`] names the module its trait or type is *defined*
    /// in, rather than one that re-exports it.
    ///
    /// A re-export path still resolves -- the re-exporting scope's namespace holds the item --
    /// so a wrong path fails silently rather than loudly: [`TraitRequest::Path`] compares a path
    /// for equality against the canonical one an impl carries, and so simply matches nothing.
    /// That is how the `*Assign` and `Index` paths stayed wrong while looking fine.
    ///
    /// [`TraitRequest::Path`]: crate::packages::TraitRequest::Path
    pub fn validate(&self, context: &LoadContext) -> Result<()> {
        let mut wrong = Vec::new();
        for (name, path) in self.traits.all() {
            match context.packages.trait_item(path) {
                Ok(item) if item.trait_path() == path => {}
                Ok(item) => wrong.push(format!(
                    "`{name}`: declared as `{path}`, but the trait is defined at `{}`",
                    item.trait_path()
                )),
                Err(err) => wrong.push(format!("`{name}`: `{path}` does not resolve: {err}")),
            }
        }
        ensure!(
            wrong.is_empty(),
            ErrorLevel::Detailed,
            "invalid well-known trait paths:\n{}",
            wrong.join("\n")
        );

        for (name, path) in self.types.all_enums() {
            match context.packages.enum_item(path) {
                Ok(item) if item.enum_scope_path() == path => {}
                Ok(item) => wrong.push(format!(
                    "`{name}`: declared as `{path}`, but the type is defined at `{}`",
                    item.enum_scope_path()
                )),
                Err(err) => wrong.push(format!("`{name}`: `{path}` does not resolve: {err}")),
            }
        }
        for (name, path) in self.types.all_structs() {
            match context.packages.struct_item(path) {
                Ok(item) if item.struct_scope_path() == path => {}
                Ok(item) => wrong.push(format!(
                    "`{name}`: declared as `{path}`, but the type is defined at `{}`",
                    item.struct_scope_path()
                )),
                Err(err) => wrong.push(format!("`{name}`: `{path}` does not resolve: {err}")),
            }
        }
        ensure!(
            wrong.is_empty(),
            ErrorLevel::Detailed,
            "invalid well-known type paths:\n{}",
            wrong.join("\n")
        );

        Ok(())
    }
}

pub struct WellKnownTraits {
    pub add: TraitPath,
    pub add_assign: TraitPath,
    pub async_fn: TraitPath,
    pub async_fn_mut: TraitPath,
    pub async_fn_once: TraitPath,
    pub bit_and: TraitPath,
    pub bit_and_assign: TraitPath,
    pub bit_or: TraitPath,
    pub bit_or_assign: TraitPath,
    pub bit_xor: TraitPath,
    pub bit_xor_assign: TraitPath,
    pub deref: TraitPath,
    pub deref_mut: TraitPath,
    pub div: TraitPath,
    pub div_assign: TraitPath,
    pub drop: TraitPath,
    pub destruct: TraitPath,
    pub fn_: TraitPath,
    pub fn_ptr: TraitPath,
    pub fn_mut: TraitPath,
    pub fn_once: TraitPath,
    pub all_fn_traits: [TraitPath; 3],
    pub index: TraitPath,
    pub index_mut: TraitPath,
    pub into_iterator: TraitPath,
    pub iterator: TraitPath,
    pub mul: TraitPath,
    pub mul_assign: TraitPath,
    pub neg: TraitPath,
    pub not: TraitPath,
    pub range_bounds: TraitPath,
    pub rem: TraitPath,
    pub rem_assign: TraitPath,
    pub shl: TraitPath,
    pub shl_assign: TraitPath,
    pub shr: TraitPath,
    pub shr_assign: TraitPath,
    pub sub: TraitPath,
    pub sub_assign: TraitPath,

    pub partial_eq: TraitPath,
    pub partial_ord: TraitPath,

    pub clone: TraitPath,
    pub copy: TraitPath,

    pub tuple: TraitPath,

    pub sized: TraitPath,
    pub meta_sized: TraitPath,
    pub pointee_sized: TraitPath,
    pub pointee: TraitPath,
    pub try_: TraitPath,
    pub from_residual: TraitPath,
}

impl WellKnownTraits {
    pub fn new() -> Self {
        let fn_ = trait_("core::ops::function::Fn");
        let fn_mut = trait_("core::ops::function::FnMut");
        let fn_once = trait_("core::ops::function::FnOnce");

        Self {
            add: trait_("core::ops::arith::Add"),
            add_assign: trait_("core::ops::arith::AddAssign"),
            async_fn: trait_("core::ops::async_function::AsyncFn"),
            async_fn_mut: trait_("core::ops::async_function::AsyncFnMut"),
            async_fn_once: trait_("core::ops::async_function::AsyncFnOnce"),
            bit_and: trait_("core::ops::bit::BitAnd"),
            bit_and_assign: trait_("core::ops::bit::BitAndAssign"),
            bit_or: trait_("core::ops::bit::BitOr"),
            bit_or_assign: trait_("core::ops::bit::BitOrAssign"),
            bit_xor: trait_("core::ops::bit::BitXor"),
            bit_xor_assign: trait_("core::ops::bit::BitXorAssign"),
            deref: trait_("core::ops::deref::Deref"),
            deref_mut: trait_("core::ops::deref::DerefMut"),
            div: trait_("core::ops::arith::Div"),
            div_assign: trait_("core::ops::arith::DivAssign"),
            drop: trait_("core::ops::drop::Drop"),
            destruct: trait_("core::marker::Destruct"),
            all_fn_traits: [fn_.clone(), fn_mut.clone(), fn_once.clone()],
            fn_,
            fn_ptr: trait_("core::marker::FnPtr"),
            fn_mut,
            fn_once,
            index: trait_("core::ops::index::Index"),
            index_mut: trait_("core::ops::index::IndexMut"),
            into_iterator: trait_("core::iter::traits::collect::IntoIterator"),
            iterator: trait_("core::iter::traits::iterator::Iterator"),
            mul: trait_("core::ops::arith::Mul"),
            mul_assign: trait_("core::ops::arith::MulAssign"),
            neg: trait_("core::ops::arith::Neg"),
            not: trait_("core::ops::bit::Not"),
            range_bounds: trait_("core::ops::range::RangeBounds"),
            rem: trait_("core::ops::arith::Rem"),
            rem_assign: trait_("core::ops::arith::RemAssign"),
            shl: trait_("core::ops::bit::Shl"),
            shl_assign: trait_("core::ops::bit::ShlAssign"),
            shr: trait_("core::ops::bit::Shr"),
            shr_assign: trait_("core::ops::bit::ShrAssign"),
            sub: trait_("core::ops::arith::Sub"),
            sub_assign: trait_("core::ops::arith::SubAssign"),

            partial_eq: trait_("core::cmp::PartialEq"),
            partial_ord: trait_("core::cmp::PartialOrd"),

            clone: trait_("core::clone::Clone"),
            copy: trait_("core::marker::Copy"),

            tuple: trait_("core::marker::Tuple"),

            sized: trait_("core::marker::Sized"),
            meta_sized: trait_("core::marker::MetaSized"),
            pointee_sized: trait_("core::marker::PointeeSized"),
            pointee: trait_("core::ptr::metadata::Pointee"),
            try_: trait_("core::ops::try_trait::Try"),
            from_residual: trait_("core::ops::try_trait::FromResidual"),
        }
    }

    pub fn all(&self) -> Vec<(&'static str, &TraitPath)> {
        vec![
            ("add", &self.add),
            ("add_assign", &self.add_assign),
            ("async_fn", &self.async_fn),
            ("async_fn_mut", &self.async_fn_mut),
            ("async_fn_once", &self.async_fn_once),
            ("bit_and", &self.bit_and),
            ("bit_and_assign", &self.bit_and_assign),
            ("bit_or", &self.bit_or),
            ("bit_or_assign", &self.bit_or_assign),
            ("bit_xor", &self.bit_xor),
            ("bit_xor_assign", &self.bit_xor_assign),
            ("clone", &self.clone),
            ("copy", &self.copy),
            ("deref", &self.deref),
            ("deref_mut", &self.deref_mut),
            ("div", &self.div),
            ("div_assign", &self.div_assign),
            ("drop", &self.drop),
            ("destruct", &self.destruct),
            ("fn_", &self.fn_),
            ("fn_ptr", &self.fn_ptr),
            ("fn_mut", &self.fn_mut),
            ("fn_once", &self.fn_once),
            ("index", &self.index),
            ("index_mut", &self.index_mut),
            ("into_iterator", &self.into_iterator),
            ("iterator", &self.iterator),
            ("mul", &self.mul),
            ("mul_assign", &self.mul_assign),
            ("neg", &self.neg),
            ("not", &self.not),
            ("partial_eq", &self.partial_eq),
            ("partial_ord", &self.partial_ord),
            ("meta_sized", &self.meta_sized),
            ("pointee_sized", &self.pointee_sized),
            ("pointee", &self.pointee),
            ("range_bounds", &self.range_bounds),
            ("rem", &self.rem),
            ("rem_assign", &self.rem_assign),
            ("shl", &self.shl),
            ("shl_assign", &self.shl_assign),
            ("shr", &self.shr),
            ("shr_assign", &self.shr_assign),
            ("sized", &self.sized),
            ("sub", &self.sub),
            ("sub_assign", &self.sub_assign),
            ("tuple", &self.tuple),
            ("try_", &self.try_),
            ("from_residual", &self.from_residual),
        ]
    }
}

pub struct WellKnownTypes {
    pub box_: ScopePath,
    pub control_flow: ScopePath,
    pub option: ScopePath,
    pub ordering: ScopePath,
    pub location: ScopePath,
    pub manually_drop: ScopePath,
    pub phantom_data: ScopePath,
    pub unsafe_cell: ScopePath,
    /// The structs a range expression builds, by which bounds it has.
    pub range: ScopePath,
    pub range_from: ScopePath,
    pub range_full: ScopePath,
    pub range_inclusive: ScopePath,
    pub range_to: ScopePath,
    pub range_to_inclusive: ScopePath,
}

impl WellKnownTypes {
    pub fn new() -> Self {
        Self {
            box_: type_("alloc::boxed::Box"),
            control_flow: type_("core::ops::control_flow::ControlFlow"),
            option: type_("core::option::Option"),
            ordering: type_("core::cmp::Ordering"),
            location: type_("core::panic::location::Location"),
            manually_drop: type_("core::mem::manually_drop::ManuallyDrop"),
            phantom_data: type_("core::marker::PhantomData"),
            unsafe_cell: type_("core::cell::UnsafeCell"),
            range: type_("core::ops::range::Range"),
            range_from: type_("core::ops::range::RangeFrom"),
            range_full: type_("core::ops::range::RangeFull"),
            range_inclusive: type_("core::ops::range::RangeInclusive"),
            range_to: type_("core::ops::range::RangeTo"),
            range_to_inclusive: type_("core::ops::range::RangeToInclusive"),
        }
    }

    pub fn all_enums(&self) -> Vec<(&'static str, &ScopePath)> {
        vec![
            ("control_flow", &self.control_flow),
            ("option", &self.option),
            ("ordering", &self.ordering),
        ]
    }

    pub fn all_structs(&self) -> Vec<(&'static str, &ScopePath)> {
        vec![
            ("box", &self.box_),
            ("location", &self.location),
            ("manually_drop", &self.manually_drop),
            ("phantom_data", &self.phantom_data),
            ("unsafe_cell", &self.unsafe_cell),
            ("range", &self.range),
            ("range_from", &self.range_from),
            ("range_full", &self.range_full),
            ("range_inclusive", &self.range_inclusive),
            ("range_to", &self.range_to),
            ("range_to_inclusive", &self.range_to_inclusive),
        ]
    }
}
