use {
    crate::{
        method::{Method, MethodKind::Builtin},
        type_::Type,
        value::{BoolValue, U32Value, Value},
    },
    proc_macro2::Span,
    std::{collections::HashMap, rc::Rc},
    syn::Ident,
};

fn builtin<F>(receiver: Type, name: &str, args: Vec<Type>, return_type: Type, f: F) -> Method
where
    F: Fn(&[Box<dyn Value>]) -> Box<dyn Value> + 'static,
{
    Method {
        self_type: receiver.clone(),
        trait_: None,
        receiver_type: Some(receiver),
        name: Ident::new(name, Span::call_site()),
        arguments: args,
        return_type,
        kind: Builtin(Rc::new(f)),
    }
}

pub fn builtin_methods() -> Vec<Method> {
    vec![
        builtin(Type::Bool, "eq", vec![Type::Bool], Type::Bool, |args| {
            assert_eq!(args.len(), 2);
            let a = args[0]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            let b = args[1]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            Box::new(BoolValue(a.0 == b.0))
        }),
        builtin(Type::U32, "eq", vec![Type::U32], Type::Bool, |args| {
            assert_eq!(args.len(), 2);
            let a = args[0]
                .downcast_ref::<U32Value>()
                .expect("value type mismatch");
            let b = args[1]
                .downcast_ref::<U32Value>()
                .expect("value type mismatch");
            Box::new(BoolValue(a.0 == b.0))
        }),
        builtin(Type::Bool, "bitor", vec![Type::Bool], Type::Bool, |args| {
            assert_eq!(args.len(), 2);
            let a = args[0]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            let b = args[1]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            Box::new(BoolValue(a.0 | b.0))
        }),
        builtin(Type::Bool, "bitand", vec![Type::Bool], Type::Bool, |args| {
            assert_eq!(args.len(), 2);
            let a = args[0]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            let b = args[1]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            Box::new(BoolValue(a.0 & b.0))
        }),
        builtin(Type::Bool, "bitxor", vec![Type::Bool], Type::Bool, |args| {
            assert_eq!(args.len(), 2);
            let a = args[0]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            let b = args[1]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            Box::new(BoolValue(a.0 ^ b.0))
        }),
        builtin(
            Type::U32,
            "wrapping_add",
            vec![Type::U32],
            Type::U32,
            |args| {
                assert_eq!(args.len(), 2);
                let a = args[0]
                    .downcast_ref::<U32Value>()
                    .expect("value type mismatch");
                let b = args[1]
                    .downcast_ref::<U32Value>()
                    .expect("value type mismatch");
                Box::new(U32Value(a.0.wrapping_add(b.0)))
            },
        ),
        builtin(
            Type::U32,
            "panicking_add",
            vec![Type::U32],
            Type::U32,
            |args| {
                assert_eq!(args.len(), 2);
                let a = args[0]
                    .downcast_ref::<U32Value>()
                    .expect("value type mismatch");
                let b = args[1]
                    .downcast_ref::<U32Value>()
                    .expect("value type mismatch");
                Box::new(U32Value(
                    a.0.checked_add(b.0).expect("attempt to add with overflow"),
                ))
            },
        ),
        builtin(
            Type::U32,
            "wrapping_sub",
            vec![Type::U32],
            Type::U32,
            |args| {
                assert_eq!(args.len(), 2);
                let a = args[0]
                    .downcast_ref::<U32Value>()
                    .expect("value type mismatch");
                let b = args[1]
                    .downcast_ref::<U32Value>()
                    .expect("value type mismatch");
                Box::new(U32Value(a.0.wrapping_sub(b.0)))
            },
        ),
        builtin(
            Type::U32,
            "panicking_sub",
            vec![Type::U32],
            Type::U32,
            |args| {
                assert_eq!(args.len(), 2);
                let a = args[0]
                    .downcast_ref::<U32Value>()
                    .expect("value type mismatch");
                let b = args[1]
                    .downcast_ref::<U32Value>()
                    .expect("value type mismatch");
                Box::new(U32Value(
                    a.0.checked_sub(b.0)
                        .expect("attempt to subtract with overflow"),
                ))
            },
        ),
    ]
}

pub struct TypeStorage {
    types: HashMap<String, Type>,
}

impl TypeStorage {
    pub fn get(&self, name: &str) -> Option<&Type> {
        self.types.get(name)
    }
}

pub fn builtin_types() -> TypeStorage {
    TypeStorage {
        types: HashMap::from([
            ("u32".to_string(), Type::U32),
            ("bool".to_string(), Type::Bool),
            ("()".to_string(), Type::Unit),
        ]),
    }
}
