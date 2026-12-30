//! What the prototypes of a binary's store state about a function that its
//! decompilation rests on: that it returns a `float` or a `double`, which is
//! then what XMM0 holds at each return, whatever else the code does with it.
//! Only a prototype a user declared or the matched debug information gives
//! counts.

use std::{collections::HashMap, path::Path};

use sha2::{Digest as _, Sha256};

use super::{
    c::Resolver,
    model::{DefKind, Encoding, Signature, Ty},
    store,
};
use crate::annotations::{self, AnnotationSet};

/// A function whose prototype states a `float` or `double` result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloatResult {
    /// The width of the result: 32 or 64.
    pub bits: u8,
    /// What XMM0 holds at the entry is a parameter: under Microsoft x64 the
    /// first one is a `float` or `double`, under System V any one is.
    pub of_float: bool,
    /// DWARF describes a concrete instance of an abstract function there: as
    /// it is, or a copy GCC changed (`f.isra.0`), which may return nothing.
    /// Only the symbol tells ([`of_symbol`](Self::of_symbol)).
    pub copy: bool,
}

impl FloatResult {
    /// What tells two stated results apart in a digest.
    pub(crate) fn key(self) -> [u8; 3] {
        [self.bits, u8::from(self.of_float), u8::from(self.copy)]
    }

    /// The result where the function has the symbol `symbol`, `None` where
    /// it has none that is known: a prototype says nothing of the result of
    /// a changed copy.
    pub fn of_symbol(self, symbol: Option<&str>) -> Option<Self> {
        match symbol {
            Some(symbol) => !store::clone_symbol(symbol),
            None => !self.copy,
        }
        .then_some(self)
    }
}

/// The result the prototype of the function at `address` states, when it is
/// a `float` or `double` under an x86-64 convention.
pub fn float_result(root: &Path, binary_id: &str, address: u64) -> Option<FloatResult> {
    let set = annotations::load(root, binary_id).ok()?;
    set.memo("types.stated_floats", || float_results(&set))
        .get(&address)
        .copied()
}

/// A digest of every result [`float_result`] states in a binary, `None`
/// where there is none: what a plan to decompile all its functions rests on.
pub fn digest(root: &Path, binary_id: &str) -> Option<String> {
    let set = annotations::load(root, binary_id).ok()?;
    let results = set.memo("types.stated_floats", || float_results(&set));
    let digest = set.memo("types.stated_floats_digest", || {
        let mut rows: Vec<_> = results.iter().collect();
        rows.sort_unstable_by_key(|(address, _)| **address);
        (!rows.is_empty()).then(|| {
            let mut hasher = Sha256::new();
            for (address, stated) in rows {
                hasher.update(address.to_le_bytes());
                hasher.update(stated.key());
            }
            format!("{:x}", hasher.finalize())
        })
    });
    (*digest).clone()
}

fn float_results(set: &AnnotationSet) -> HashMap<u64, FloatResult> {
    let Some((abi, platform)) = store::config_of(set) else {
        return HashMap::new();
    };
    let microsoft = match abi.name {
        "win64" => true,
        "sysv-x86_64" => false,
        _ => return HashMap::new(),
    };
    let resolvers = store::Resolvers::new(set, &abi, platform);
    set.kind(store::SIGNATURE)
        .filter_map(|(key, entry)| {
            let address = annotations::parse_address_key(key)?;
            if !matches!(
                store::provenance(set, &entry.value),
                store::DECLARED | store::DEBUG_INFO
            ) {
                return None;
            }
            let signature = store::signature_from_json(&entry.value).ok()?;
            let mut stated = stated(&signature, microsoft, &resolvers)?;
            stated.copy = store::unpack(&entry.value)["clone"] == true;
            Some((address, stated))
        })
        .collect()
}

fn stated(signature: &Signature, microsoft: bool, resolver: &dyn Resolver) -> Option<FloatResult> {
    let bits = float_bits(signature.ret.as_ref()?, resolver)?;
    let mut params = signature
        .params
        .iter()
        .map(|(_, ty)| float_bits(ty, resolver).is_some());
    Some(FloatResult {
        bits,
        of_float: if microsoft {
            params.next().unwrap_or(false)
        } else {
            params.any(|float| float)
        },
        copy: false,
    })
}

/// The width of `ty` where it is a `float` or `double`, by whatever name.
fn float_bits(ty: &Ty, resolver: &dyn Resolver) -> Option<u8> {
    let mut ty = ty.clone();
    for _ in 0..32 {
        ty = match ty {
            Ty::Qualified { ty, .. } => *ty,
            Ty::Named {
                kind: DefKind::Typedef,
                name,
            } => resolver.lookup(DefKind::Typedef, &name)?.target?,
            Ty::Base {
                encoding: Encoding::Float,
                size: 4,
                ..
            } => return Some(32),
            Ty::Base {
                encoding: Encoding::Float,
                size: 8,
                ..
            } => return Some(64),
            _ => return None,
        };
    }
    None
}
