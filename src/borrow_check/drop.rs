//! What dropping a value can reach, and a few more things the type of a value says about
//! how long what it borrows has to stay.
//!
//! Dropping a value runs the `Drop` implementation of its type, if it has one, and then
//! drops its fields. An implementation can use anything the value borrows, so every lifetime
//! in the type has to be alive when it runs. One that marks a parameter `#[may_dangle]`
//! promises not to use what the parameter stands for, beyond dropping it.

use {
    crate::{
        ErrorLevel, Result, ScopePath,
        borrow_check::{
            adt::{Adts, adt_parts},
            places::{Parent, PlaceTypes},
            regions::{RegionVids, as_vid, erase, regions_in},
        },
        definitions::{Knowns, ParameterValue},
        packages::{Definitions, TraitRequest},
        type_::{RegionVid, Type},
        well_known::WELL_KNOWN,
    },
    indexmap::IndexMap,
    std::{
        cell::RefCell,
        collections::{HashMap, HashSet},
        rc::Rc,
    },
};

/// The `Drop` implementation of each struct, enum and union asked about so far. There is at
/// most one for all the types a declaration makes.
#[derive(Default)]
pub struct DropImpls(RefCell<HashMap<ScopePath, Option<Rc<DropImpl>>>>);

/// The parameters of a type that its `Drop` implementation marks `#[may_dangle]`, by their
/// position among the lifetime arguments and among the other arguments of the type.
#[derive(Default)]
struct DropImpl {
    dangling_lifetimes: HashSet<usize>,
    dangling_types: HashSet<usize>,
}

impl DropImpl {
    fn read(item: &syn::ItemImpl) -> Self {
        let mut lifetimes = HashSet::new();
        let mut types = HashSet::new();
        let may_dangle =
            |attrs: &[syn::Attribute]| attrs.iter().any(|attr| attr.path().is_ident("may_dangle"));
        for param in &item.generics.params {
            match param {
                syn::GenericParam::Lifetime(param) => {
                    if may_dangle(&param.attrs) {
                        lifetimes.insert(param.lifetime.ident.to_string());
                    }
                }
                syn::GenericParam::Type(param) => {
                    if may_dangle(&param.attrs) {
                        types.insert(param.ident.to_string());
                    }
                }
                syn::GenericParam::Const(_) => {}
            }
        }
        let mut output = Self::default();
        // The implementation is for the type with its own parameters as the arguments, so
        // where a parameter is written says which argument it is. One that cannot be found
        // that way is taken as used.
        let syn::Type::Path(self_type) = &*item.self_ty else {
            return output;
        };
        let arguments = match self_type.path.segments.last().map(|last| &last.arguments) {
            Some(syn::PathArguments::AngleBracketed(arguments)) => &arguments.args,
            _ => return output,
        };
        let mut lifetime_count = 0;
        let mut other_count = 0;
        for argument in arguments {
            match argument {
                syn::GenericArgument::Lifetime(lifetime) => {
                    if lifetimes.contains(&lifetime.ident.to_string()) {
                        output.dangling_lifetimes.insert(lifetime_count);
                    }
                    lifetime_count += 1;
                }
                syn::GenericArgument::Type(syn::Type::Path(type_)) => {
                    let ident = type_.path.get_ident().map(ToString::to_string);
                    if ident.is_some_and(|ident| types.contains(&ident)) {
                        output.dangling_types.insert(other_count);
                    }
                    other_count += 1;
                }
                _ => other_count += 1,
            }
        }
        output
    }

    fn may_dangle(&self) -> bool {
        !self.dangling_lifetimes.is_empty() || !self.dangling_types.is_empty()
    }
}

impl PlaceTypes<'_> {
    /// The `Drop` implementation of `type_`, a struct, enum or union declared at `path`.
    fn drop_impl(
        &self,
        type_: &Type,
        path: &ScopePath,
        knowns: &Knowns,
    ) -> Result<Option<Rc<DropImpl>>> {
        if let Some(known) = self.drop_impls.0.borrow().get(path) {
            return Ok(known.clone());
        }
        let is_closure = matches!(type_, Type::Struct(struct_) if struct_.is_closure());
        let found = if is_closure {
            None
        } else {
            self.adts
                .definitions()
                .find_trait_impl(
                    &erase(type_),
                    TraitRequest::Path(&WELL_KNOWN.traits.drop),
                    knowns,
                    ErrorLevel::Detailed,
                )?
                .map(|found| Rc::new(DropImpl::read(found.syn_item())))
        };
        self.drop_impls
            .0
            .borrow_mut()
            .insert(path.clone(), found.clone());
        Ok(found)
    }

    /// What it means for a borrow that it goes through a field of a value of type `type_`.
    pub fn parent(&self, type_: &Type, knowns: &Knowns) -> Result<Parent> {
        let Some((path, _, _)) = adt_parts(type_) else {
            return Ok(Parent::default());
        };
        Ok(Parent {
            is_union: matches!(type_, Type::Union(_)),
            has_drop_code: self.drop_impl(type_, path, knowns)?.is_some(),
        })
    }

    /// The regions that have to be alive when a value of type `type_` is dropped, because
    /// the code that drops it may use what is borrowed for them.
    pub fn drop_regions(&self, type_: &Type, knowns: &Knowns) -> Result<Vec<RegionVid>> {
        let mut regions = Vec::new();
        // Most types borrow nothing, and are not worth looking into.
        if !regions_in(type_).is_empty() {
            self.add_drop_regions(type_, knowns, &mut Vec::new(), &mut regions)?;
            regions.sort();
            regions.dedup();
        }
        Ok(regions)
    }

    fn add_drop_regions(
        &self,
        type_: &Type,
        knowns: &Knowns,
        in_progress: &mut Vec<Type>,
        out: &mut Vec<RegionVid>,
    ) -> Result<()> {
        match type_ {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Ref(_)
            | Type::Pointer(_)
            | Type::Fn(_)
            // Whatever a type parameter stands for, the body cannot name its lifetimes.
            | Type::Parameter(_)
            | Type::Closure(_)
            | Type::Infer
            | Type::Unknown(_) => {}
            Type::Tuple(tuple) => {
                for field in tuple.fields() {
                    self.add_drop_regions(field, knowns, in_progress, out)?;
                }
            }
            Type::Array(array) => self.add_drop_regions(array.item(), knowns, in_progress, out)?,
            Type::Slice(slice) => self.add_drop_regions(slice.item(), knowns, in_progress, out)?,
            // Nothing says what is in there, so it may use everything.
            Type::AssociatedType(_) | Type::Dyn(_) => out.extend(regions_in(type_)),
            Type::Struct(_) | Type::Enum(_) | Type::Union(_) => {
                let Some((path, values, regions)) = adt_parts(type_) else {
                    return Ok(());
                };
                // The whole point of `ManuallyDrop<T>`: the `T` inside is never dropped.
                if *path == WELL_KNOWN.types.manually_drop {
                    return Ok(());
                }
                if let Some(drop_impl) = self.drop_impl(type_, path, knowns)? {
                    for (index, region) in regions.iter().enumerate() {
                        if !drop_impl.dangling_lifetimes.contains(&index) {
                            out.extend(as_vid(region));
                        }
                    }
                    for (index, value) in values.iter().enumerate() {
                        let ParameterValue::Type(value) = value else {
                            continue;
                        };
                        if drop_impl.dangling_types.contains(&index) {
                            self.add_drop_regions(value, knowns, in_progress, out)?;
                        } else {
                            out.extend(regions_in(value));
                        }
                    }
                    // Every region of the type is in already.
                    if !drop_impl.may_dangle() {
                        return Ok(());
                    }
                }
                // The fields of a union are not dropped: nothing knows which one is there.
                if matches!(type_, Type::Union(_)) {
                    return Ok(());
                }
                // A type that is a part of itself: the same type again adds nothing, and
                // one with other arguments is not followed any further.
                let again = in_progress
                    .iter()
                    .find(|outer| adt_parts(outer).is_some_and(|(outer, _, _)| outer == path));
                if let Some(outer) = again {
                    if outer != type_ || regions_in(outer) != regions_in(type_) {
                        out.extend(regions_in(type_));
                    }
                    return Ok(());
                }
                let fields = self.field_types(type_)?;
                in_progress.push(type_.clone());
                for field in &fields {
                    self.add_drop_regions(field, knowns, in_progress, out)?;
                }
                in_progress.pop();
            }
        }
        Ok(())
    }

    /// What the declaration of `type_` alone says, whatever is in its fields: a `Drop`
    /// implementation of its own, or being the `UnsafeCell`.
    fn own_qualifs(&self, type_: &Type, knowns: &Knowns) -> Result<Qualifs> {
        let Some((path, _, _)) = adt_parts(type_) else {
            return Ok(Qualifs::NONE);
        };
        Ok(Qualifs {
            needs_drop: *path != WELL_KNOWN.types.manually_drop
                && self.drop_impl(type_, path, knowns)?.is_some(),
            has_interior_mutability: *path == WELL_KNOWN.types.unsafe_cell,
        })
    }

    /// Whether dropping a value of type `type_` may run any code.
    pub fn needs_drop(&self, type_: &Type, knowns: &Knowns) -> Result<bool> {
        self.any_part(type_, knowns, &mut Vec::new(), Question::NeedsDrop)
    }

    /// Whether a value of type `type_` may be written to through a shared reference: it has
    /// an `UnsafeCell` somewhere in it.
    pub fn has_interior_mutability(&self, type_: &Type, knowns: &Knowns) -> Result<bool> {
        self.any_part(
            type_,
            knowns,
            &mut Vec::new(),
            Question::HasInteriorMutability,
        )
    }

    /// Whether the answer to `question` is yes for `type_` or for a part of it. Where
    /// nothing says, the answer is yes.
    fn any_part(
        &self,
        type_: &Type,
        knowns: &Knowns,
        in_progress: &mut Vec<ScopePath>,
        question: Question,
    ) -> Result<bool> {
        Ok(match type_ {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Ref(_)
            | Type::Pointer(_)
            | Type::Fn(_) => false,
            Type::Tuple(tuple) => {
                for field in tuple.fields() {
                    if self.any_part(field, knowns, in_progress, question)? {
                        return Ok(true);
                    }
                }
                false
            }
            Type::Array(array) => self.any_part(array.item(), knowns, in_progress, question)?,
            Type::Slice(slice) => self.any_part(slice.item(), knowns, in_progress, question)?,
            Type::Parameter(_) | Type::AssociatedType(_) => match question {
                Question::NeedsDrop => !self.adts.definitions().is_copy(&erase(type_), knowns),
                Question::HasInteriorMutability => true,
            },
            Type::Dyn(_) | Type::Closure(_) | Type::Infer | Type::Unknown(_) => true,
            Type::Struct(_) | Type::Enum(_) | Type::Union(_) => {
                let Some((path, _, _)) = adt_parts(type_) else {
                    return Ok(true);
                };
                match question {
                    Question::NeedsDrop => {
                        if *path == WELL_KNOWN.types.manually_drop {
                            return Ok(false);
                        }
                        if self.drop_impl(type_, path, knowns)?.is_some() {
                            return Ok(true);
                        }
                        if matches!(type_, Type::Union(_)) {
                            return Ok(false);
                        }
                    }
                    Question::HasInteriorMutability => {
                        if *path == WELL_KNOWN.types.unsafe_cell {
                            return Ok(true);
                        }
                    }
                }
                // A type that is a part of itself adds nothing to its own answer.
                if in_progress.contains(path) {
                    return Ok(false);
                }
                let fields = self.field_types(type_)?;
                in_progress.push(path.clone());
                let mut answer = false;
                for field in &fields {
                    if self.any_part(field, knowns, in_progress, question)? {
                        answer = true;
                        break;
                    }
                }
                in_progress.pop();
                answer
            }
        })
    }
}

#[derive(Clone, Copy)]
enum Question {
    NeedsDrop,
    HasInteriorMutability,
}

/// What keeps a constant from being promoted: see [`TypeQualifs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Qualifs {
    /// Dropping the value may run code.
    pub needs_drop: bool,
    /// The value may be written to through a shared reference.
    pub has_interior_mutability: bool,
}

impl Qualifs {
    pub const NONE: Qualifs = Qualifs {
        needs_drop: false,
        has_interior_mutability: false,
    };

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }

    pub fn or(self, other: Qualifs) -> Qualifs {
        Qualifs {
            needs_drop: self.needs_drop || other.needs_drop,
            has_interior_mutability: self.has_interior_mutability || other.has_interior_mutability,
        }
    }
}

/// Answers what a value can be said to be from its type alone, for lowering to decide
/// which constants to promote.
///
/// The answers are those the borrow checker goes by, but they are needed where it does not
/// run as well: a promoted constant is one at execution.
pub struct TypeQualifs<'a>(PlaceTypes<'a>);

impl<'a> TypeQualifs<'a> {
    pub fn new(
        definitions: Definitions<'a>,
        scope_path: &'a ScopePath,
        knowns: &'a Knowns,
    ) -> Self {
        let vids = RegionVids::default();
        let static_region = vids.fresh();
        Self(PlaceTypes {
            locals: IndexMap::new(),
            adts: Adts::new(definitions),
            vids,
            static_region,
            drop_impls: DropImpls::default(),
            scope_path,
            knowns,
            universal: RefCell::new(HashMap::new()),
        })
    }

    /// What any value of type `type_` may be.
    pub fn of_type(&self, type_: &Type) -> Result<Qualifs> {
        Ok(Qualifs {
            needs_drop: self.0.needs_drop(type_, self.0.knowns)?,
            has_interior_mutability: self.0.has_interior_mutability(type_, self.0.knowns)?,
        })
    }

    /// What a value of type `type_` is whatever its fields hold: its type has a `Drop`
    /// implementation of its own, or is the `UnsafeCell`.
    pub fn of_declaration(&self, type_: &Type) -> Result<Qualifs> {
        self.0.own_qualifs(type_, self.0.knowns)
    }
}
