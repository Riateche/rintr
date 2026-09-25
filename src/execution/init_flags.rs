//! Which places a body tracks the initialization of, and how they nest.
//!
//! One flag per tracked place, holding one bit of truth: *the part of this place that no
//! descendant flag covers is initialized*. A struct whose second field has been moved away is a
//! set flag on the struct and a clear flag on that field.
//!
//! The table is built by [`collect_drop_flags`](crate::type_check::collect_drop_flags) at the end
//! of lowering and stored on the [`Body`](crate::execution::Body). Every local is in it; a place
//! nested in one is there only if the body can take it apart.

use {
    crate::execution::place::Place,
    std::{collections::HashMap, ops::Range},
};

/// Index of a flag in a body's [`DropFlags`].
///
/// Flags are in depth-first pre-order, so a place comes before everything nested in it and a
/// whole subtree is one contiguous range -- which is what makes "is all of this initialized?"
/// one read of the frame's bytes rather than a tree walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InitFlagId(usize);

impl InitFlagId {
    pub fn index(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone)]
struct FlagNode {
    place: Place,
    parent: Option<InitFlagId>,
    /// One past the last flag nested in this one.
    subtree_end: usize,
}

/// The initialization flags of one body.
#[derive(Debug, Clone, Default)]
pub struct InitFlags {
    nodes: Vec<FlagNode>,
    by_place: HashMap<Place, InitFlagId>,
}

impl InitFlags {
    /// The flag describing exactly this place, if it has one.
    pub fn exact(&self, place: &Place) -> Option<InitFlagId> {
        self.by_place.get(place).copied()
    }

    /// The innermost flag that says anything about this place.
    ///
    /// A place with no flag of its own is covered by the nearest enclosing one: reading `p.b`
    /// when only `p.a` is tracked asks `p`.
    pub fn closest_parent(&self, place: &Place) -> Option<InitFlagId> {
        let mut place = place.flag_path();
        loop {
            if let Some(id) = self.exact(&place) {
                return Some(id);
            }
            place = place.parent()?;
        }
    }

    /// The flags of this place and of everything nested in it.
    ///
    /// Contiguous by construction -- flags are numbered depth-first -- which is what lets the
    /// frame set or clear a whole value's state with a single write.
    pub fn subtree(&self, id: InitFlagId) -> Range<usize> {
        id.0..self.nodes[id.0].subtree_end
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Every flag that describes part of a local rather than the whole of it.
    pub fn nested(&self) -> impl Iterator<Item = &Place> {
        self.nodes
            .iter()
            .map(|node| &node.place)
            .filter(|place| !place.projections.is_empty())
    }
}

/// Collects the places a body tracks, then orders them for [`InitFlags`].
///
/// Registration order is whatever the walk over the body happens to be, so the tree is built
/// first and then rearranged into depth-first ordering.
#[derive(Debug, Default)]
pub struct InitFlagsBuilder {
    places: Vec<Place>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
    by_place: HashMap<Place, usize>,
}

impl InitFlagsBuilder {
    /// Register `place` and every place it is nested in.
    ///
    /// Idempotent. Anything past the leading run of field projections is ignored -- see
    /// [`Place::flag_path`].
    pub fn insert(&mut self, place: &Place) -> usize {
        let place = place.flag_path();
        if let Some(index) = self.by_place.get(&place) {
            return *index;
        }
        let parent = place.parent().map(|parent| self.insert(&parent));
        let index = self.places.len();
        self.places.push(place.clone());
        self.children.push(Vec::new());
        self.by_place.insert(place, index);
        match parent {
            Some(parent) => self.children[parent].push(index),
            None => self.roots.push(index),
        }
        index
    }

    /// Number the flags depth-first so that every subtree is a contiguous range.
    pub fn finish(self) -> InitFlags {
        let mut nodes: Vec<FlagNode> = Vec::with_capacity(self.places.len());
        let mut by_place = HashMap::with_capacity(self.places.len());
        // First element is the index of the current place.
        // Second element is ID of its already-emitted parent.
        // Reversed on push so that siblings come
        // out in registration order.
        let mut pending: Vec<(usize, Option<InitFlagId>)> = self
            .roots
            .iter()
            .rev()
            .map(|index| (*index, None))
            .collect();
        while let Some((index, parent)) = pending.pop() {
            let id = InitFlagId(nodes.len());
            let place = self.places[index].clone();
            by_place.insert(place.clone(), id);
            nodes.push(FlagNode {
                place,
                parent,
                // Fixed up once the whole subtree has been emitted.
                subtree_end: 0,
            });
            pending.extend(
                self.children[index]
                    .iter()
                    .rev()
                    .map(|child| (*child, Some(id))),
            );
            // Everything emitted from here on, until an ancestor's sibling comes up, belongs to
            // this flag's subtree -- which is what the pass below turns into a range.
        }
        // A node's subtree ends where the next node that is not a descendant begins. Walking
        // backwards, that is one past the furthest position any descendant reached.
        for index in (0..nodes.len()).rev() {
            let end = nodes[index].subtree_end.max(index + 1);
            nodes[index].subtree_end = end;
            if let Some(parent) = nodes[index].parent {
                nodes[parent.0].subtree_end = nodes[parent.0].subtree_end.max(end);
            }
        }
        InitFlags { nodes, by_place }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{execution::Projection, type_check::LocalId},
        proc_macro2::Span,
        syn::Ident,
    };

    fn local(name: &str) -> LocalId {
        LocalId::new(Ident::new(name, Span::call_site()))
    }

    fn field(place: &Place, index: usize) -> Place {
        place.clone().project(Projection::unnamed_field(index))
    }

    #[test]
    fn a_place_implies_the_places_it_is_nested_in() {
        let p = Place::local(local("p"));
        let mut builder = InitFlagsBuilder::default();
        builder.insert(&field(&field(&p, 1), 0));
        let flags = builder.finish();

        // `p` and `p.1` were never mentioned, but a flag for `p.1.0` is only meaningful
        // alongside flags for what encloses it.
        assert!(flags.exact(&p).is_some());
        assert!(flags.exact(&field(&p, 1)).is_some());
        assert!(flags.exact(&field(&field(&p, 1), 0)).is_some());
        assert_eq!(flags.len(), 3);
    }

    #[test]
    fn insert_is_idempotent() {
        let p = Place::local(local("p"));
        let mut builder = InitFlagsBuilder::default();
        builder.insert(&field(&p, 0));
        builder.insert(&p);
        builder.insert(&field(&p, 0));
        assert_eq!(builder.finish().len(), 2);
    }

    /// Everything past the leading run of field projections is not this frame's business, so a
    /// deref collapses onto the place that reaches it.
    #[test]
    fn a_place_behind_a_deref_shares_the_flag_of_the_pointer() {
        let r = Place::local(local("r"));
        let mut builder = InitFlagsBuilder::default();
        builder.insert(&field(&r, 0).project(Projection::Deref));
        let flags = builder.finish();

        assert_eq!(flags.len(), 2);
        assert_eq!(flags.exact(&field(&r, 0)), Some(InitFlagId(1)));
    }

    /// Depth-first numbering is what lets the frame read or write a whole value's state as one
    /// range of bytes.
    #[test]
    fn a_subtree_is_a_contiguous_range_of_flags() {
        let p = Place::local(local("p"));
        let q = Place::local(local("q"));
        let mut builder = InitFlagsBuilder::default();
        // Registered in an order that interleaves the two locals, as a body's statements would.
        builder.insert(&p);
        builder.insert(&q);
        builder.insert(&field(&field(&p, 0), 1));
        builder.insert(&field(&q, 0));
        builder.insert(&field(&p, 2));
        let flags = builder.finish();

        let subtree = |place: &Place| flags.subtree(flags.exact(place).expect("no flag"));
        assert_eq!(subtree(&p), 0..4);
        assert_eq!(subtree(&field(&p, 0)), 1..3);
        assert_eq!(subtree(&field(&field(&p, 0), 1)), 2..3);
        assert_eq!(subtree(&field(&p, 2)), 3..4);
        assert_eq!(subtree(&q), 4..6);
        assert_eq!(subtree(&field(&q, 0)), 5..6);
    }

    #[test]
    fn a_place_with_no_flag_is_covered_by_the_nearest_one_that_has() {
        let p = Place::local(local("p"));
        let mut builder = InitFlagsBuilder::default();
        builder.insert(&field(&p, 0));
        let flags = builder.finish();

        // `p.1` is not tracked, so `p`'s flag -- "the rest of it" -- answers for it.
        assert_eq!(flags.closest_parent(&field(&p, 1)), flags.exact(&p));
        assert_eq!(
            flags.closest_parent(&field(&field(&p, 1), 7)),
            flags.exact(&p)
        );
        // A place that has its own flag answers for itself.
        assert_eq!(
            flags.closest_parent(&field(&p, 0)),
            flags.exact(&field(&p, 0))
        );
        // Nothing says anything about a local that was never registered.
        assert_eq!(flags.closest_parent(&Place::local(local("other"))), None);
    }

    /// A field's name is documented as display-only, and places are keys here, so two spellings
    /// of the same field must not become two flags.
    #[test]
    fn a_field_is_the_same_place_however_it_is_named() {
        let p = Place::local(local("p"));
        let named = p.clone().project(Projection::named_field(
            0,
            Ident::new("a", Span::call_site()),
        ));
        let mut builder = InitFlagsBuilder::default();
        builder.insert(&named);
        builder.insert(&field(&p, 0));
        let flags = builder.finish();

        assert_eq!(flags.len(), 2);
        assert_eq!(flags.exact(&named), flags.exact(&field(&p, 0)));
    }
}
