//! Tests of the class model helpers. The RTTI readers are tested on real
//! compiler output in `tests/classes.rs`.

use super::*;

fn class(name: &str, bases: &[(&str, bool)]) -> Class {
    Class {
        name: name.to_owned(),
        raw_name: None,
        demangled: true,
        source: Source::ItaniumRtti,
        type_info: None,
        kind: None,
        hierarchy: None,
        bases: bases
            .iter()
            .map(|&(base, virtual_base)| Base {
                name: base.to_owned(),
                class: None,
                offset: 0,
                virtual_base,
                public: true,
                direct: true,
                evidence: 0,
            })
            .collect(),
        bases_partial: false,
        vtables: Vec::new(),
        derived: Vec::new(),
        constructors: Vec::new(),
        destructors: Vec::new(),
        methods: Vec::new(),
    }
}

fn table(address: u64, class: usize, slots: &[u64]) -> Vtable {
    Vtable {
        address,
        class: Some(class),
        offset: 0,
        header: None,
        slots: slots.iter().map(|&s| SlotTarget::Code(s)).collect(),
        end: "non_code_word",
        source: Source::ItaniumRtti,
        stores: Vec::new(),
    }
}

fn model() -> ClassModel {
    let mut model = ClassModel {
        format: "elf".into(),
        architecture: "x86_64".into(),
        abi: Abi::Itanium,
        classes: vec![
            class("Animal", &[]),
            class("Dog", &[("Animal", false)]),
            class("Puppy", &[("Dog", false)]),
        ],
        vtables: vec![
            table(0x3000, 1, &[0x1010, 0x1020]),
            table(0x2000, 0, &[0x1000, 0x1020]),
            table(0x4000, 2, &[0x1030, 0x1020]),
        ],
        slot_functions: HashMap::new(),
        long_held: HashMap::new(),
        base_names: Default::default(),
        by_address: BTreeMap::new(),
        by_name: HashMap::new(),
        partial_reasons: Vec::new(),
        stores_read: false,
        base_only: 0,
        unsupported: None,
        entered_elsewhere: None,
        extent_unknown: Default::default(),
        symbol_vtables: Default::default(),
        deleting: Default::default(),
        pure: Default::default(),
    };
    model.finish();
    model
}

#[test]
fn finish_links_bases_derived_tables_and_slots() {
    let model = model();
    let dog = model.class("Dog").unwrap();
    let animal = model.class("Animal").unwrap();
    assert_eq!(model.classes[dog].bases[0].class, Some(animal));
    assert_eq!(model.classes[animal].derived, vec![dog]);
    assert_eq!(model.descendants(animal, 10).len(), 2);
    // Sorted by address; each class has its table.
    assert_eq!(model.vtables[0].address, 0x2000);
    assert_eq!(model.vtable_of(dog, 0).unwrap().address, 0x3000);
    assert_eq!(model.slot_functions[&0x1020].len(), 3);
    assert_eq!(model.class_at(0x3008), Some(dog));
    assert_eq!(model.class_at(0x3010), None);
    assert_eq!(model.slot_name(0, 1), "Animal::slot_1");
}

/// The class that all others derive from names a function they have from it,
/// wherever its table lies; one that no holder is a base of all others keeps
/// the first table's name.
#[test]
fn a_function_is_named_after_the_class_it_is_inherited_from() {
    let mut model = model();
    let puppy = model.class("Puppy").unwrap();
    model.vtables.push(table(0x1000, puppy, &[0x1070, 0x1020]));
    model.classes.push(class("Stone", &[]));
    model.classes.push(class("Cat", &[("Animal", false)]));
    model.vtables.extend([
        table(0x5000, 3, &[0x1080]),
        table(0x7000, 4, &[0x1010, 0x1080]),
        table(0x8000, 4, &[0x1070]),
    ]);
    model.finish();
    let name = |function: u64| model.function_name(function).unwrap();
    assert_eq!(name(0x1020), "Animal::slot_1");
    // Held by Dog and Cat, whose base has another function there.
    assert_eq!(name(0x1010), "Dog::slot_0");
    assert_eq!(name(0x1080), "Stone::slot_0");
    assert_eq!(model.naming(0x9999), None);
}

/// Every table decides the name, not the first 64 of them: the class all
/// others derive from has the last one here.
#[test]
fn a_function_of_more_tables_than_are_listed_is_named_after_their_base() {
    let mut model = model();
    model.classes.push(class("Pet", &[]));
    for number in 0..100 {
        model
            .classes
            .push(class(&format!("Pet{number}"), &[("Pet", false)]));
        model.vtables.push(table(
            0x5000 + number * 0x100,
            4 + number as usize,
            &[0x1050],
        ));
    }
    model.vtables.push(table(0x90000, 3, &[0x1050]));
    model.finish();
    assert_eq!(model.slot_functions[&0x1050].len(), MAX_HELD);
    assert_eq!(model.holders(0x1050).len(), 101);
    assert_eq!(model.function_name(0x1050).unwrap(), "Pet::slot_0");
    model.finish();
    assert_eq!(model.holders(0x1050).len(), 101);
}

/// Classes that derive from one without a table have a function in common from
/// it; where two functions stand in that slot, neither is known to be its.
#[test]
fn a_function_is_named_after_a_base_without_a_table() {
    let mut model = model();
    let places = [
        ("One", 0x1200),
        ("Two", 0x1200),
        ("Red", 0x1300),
        ("Blue", 0x1300),
    ];
    model.classes.push(class("Shape", &[]));
    model.classes.push(class("Tone", &[]));
    model.classes.push(class("Lone", &[]));
    for (number, (name, function)) in places.into_iter().enumerate() {
        model.classes.push(class(name, &[("Shape", false)]));
        let own = 0x1210 + number as u64;
        model.vtables.push(table(
            0x5000 + number as u64 * 0x100,
            6 + number,
            &[own, function],
        ));
    }
    // Dog::slot_3 and Lone::slot_3: no base in common.
    model.vtables.push(table(0x6000, 1, &[1, 2, 3, 0x1400]));
    model.vtables.push(table(0x7000, 5, &[4, 5, 6, 0x1400]));
    model.finish();
    let first = |model: &ClassModel, function| {
        assert!(matches!(model.naming(function), Some(Naming::First(..))));
        model.function_name(function).unwrap()
    };
    assert_eq!(first(&model, 0x1200), "One::slot_1");
    assert_eq!(first(&model, 0x1300), "Red::slot_1");
    assert_eq!(first(&model, 0x1400), "Dog::slot_3");
    // Red and Blue derive from another class: one function is left.
    let tone = model.class("Tone").unwrap();
    for name in ["Red", "Blue"] {
        let class = model.class(name).unwrap();
        model.classes[class].bases[0].name = "Tone".into();
        model.classes[class].bases[0].class = Some(tone);
    }
    model.finish();
    assert_eq!(model.function_name(0x1200).unwrap(), "Shape::slot_1");
    assert_eq!(model.function_name(0x1300).unwrap(), "Tone::slot_1");
    assert_eq!(model.function_name(0x1210).unwrap(), "One::slot_0");
    // Each class has its own destructor: one in two classes' tables is two
    // of equal code. The one before the deleting one is a destructor too.
    let mut folded = model.clone();
    folded.deleting.insert(0x1200);
    folded.finish();
    assert_eq!(first(&folded, 0x1200), "One::slot_1");
    let mut pair = model.clone();
    pair.deleting.insert(0x1700);
    for table in &mut pair.vtables {
        if table.slots.get(1) == Some(&SlotTarget::Code(0x1200)) {
            table.slots.push(SlotTarget::Code(0x1700));
        }
    }
    pair.finish();
    assert_eq!(first(&pair, 0x1200), "One::slot_1");
    // The routine for pure virtual functions is of no class.
    let mut pure = model.clone();
    pure.pure.insert(0x1200);
    pure.finish();
    assert_eq!(pure.function_name(0x1200), None);
    // The same with Microsoft's ABI: no evidence of folding is asked for.
    let mut linked = model.clone();
    linked.abi = Abi::Msvc;
    linked.finish();
    assert_eq!(linked.function_name(0x1200).unwrap(), "Shape::slot_1");
    // A class derived from the base without the slot, or with a pure one.
    for slots in [
        vec![SlotTarget::Code(0x1800)],
        vec![
            SlotTarget::Code(0x1800),
            SlotTarget::Import("__cxa_pure_virtual".into()),
        ],
    ] {
        let mut other = model.clone();
        other.classes.push(class("Other", &[("Shape", false)]));
        let mut own = table(0x9000, other.classes.len() - 1, &[]);
        own.slots = slots;
        other.vtables.push(own);
        other.finish();
        assert_eq!(first(&other, 0x1200), "One::slot_1");
    }
    // A base with a table of its own does not hold the function there.
    model.vtables.push(table(0x8000, 3, &[0x1500, 0x1600]));
    model.finish();
    assert_eq!(first(&model, 0x1200), "One::slot_1");
}

/// Slot 0 of a class's second table is another function than slot 0 of its
/// first: calls to the two do not read the same.
#[test]
fn slots_of_two_tables_of_a_class_have_two_names() {
    let mut model = model();
    let dog = model.class("Dog").unwrap();
    let mut second = table(0x5000, dog, &[0x1050, 0x1020]);
    second.offset = 0x10;
    let mut construction = table(0x6000, dog, &[0x1060]);
    construction.offset = 0;
    model.vtables.extend([second, construction]);
    model.finish();
    let name = |address: u64, slot| model.slot_name(model.by_address[&address], slot);
    assert_eq!(name(0x3000, 0), "Dog::slot_0");
    assert_eq!(name(0x5000, 0), "Dog::slot_0_at_0x10");
    // One function in both tables has one name.
    assert_eq!(name(0x5000, 1), "Dog::slot_1");
    assert_eq!(name(0x6000, 0), "Dog::slot_0_of_6000");
}

#[test]
fn pointer_spellings_name_classes() {
    let model = model();
    let dog = model.class("Dog");
    for spelled in [
        "Dog*",
        "Dog const*",
        "struct Dog *",
        "const struct Dog *const volatile",
        "const Dog &",
        "Dog&&",
        "class Dog*",
    ] {
        assert_eq!(
            virtual_calls::pointee_class(spelled, &model),
            dog,
            "{spelled}"
        );
    }
    for spelled in ["Dog", "Dog**", "Dog*&", "Dog**x", "int*", "Cat*", "", "*"] {
        assert_eq!(
            virtual_calls::pointee_class(spelled, &model),
            None,
            "{spelled}"
        );
    }
}

#[test]
fn descendants_are_bounded_and_cycle_safe() {
    let mut model = model();
    // A hostile hierarchy that names itself as a base.
    model.classes[0].bases.push(Base {
        name: "Puppy".into(),
        class: None,
        offset: 0,
        virtual_base: false,
        public: true,
        direct: true,
        evidence: 0,
    });
    model.finish();
    let animal = model.class("Animal").unwrap();
    assert!(model.descendants(animal, 100).len() <= 3);
    assert_eq!(model.descendants(animal, 1).len(), 1);
}

/// P2-M16: linking derived classes and the constructors, destructors and
/// methods that symbols name does not rescan a list per entry.
#[test]
fn derived_and_member_lists_are_linked_without_rescanning() {
    const COUNT: usize = 3000;
    let mut classes = vec![class("Base", &[])];
    for index in 0..COUNT {
        // A base named twice is still one derived entry.
        classes.push(class(
            &format!("D{index}"),
            &[("Base", false), ("Base", false)],
        ));
    }
    let mut model = ClassModel {
        format: "elf".into(),
        architecture: "x86_64".into(),
        abi: Abi::Itanium,
        classes,
        vtables: Vec::new(),
        slot_functions: HashMap::new(),
        long_held: HashMap::new(),
        base_names: Default::default(),
        by_address: BTreeMap::new(),
        by_name: HashMap::new(),
        partial_reasons: Vec::new(),
        stores_read: false,
        base_only: 0,
        unsupported: None,
        entered_elsewhere: None,
        extent_unknown: Default::default(),
        symbol_vtables: Default::default(),
        deleting: Default::default(),
        pure: Default::default(),
    };
    SCAN_WORK.with(|work| work.set(0));
    model.finish();
    model.finish();
    let work = SCAN_WORK.with(std::cell::Cell::get);
    assert_eq!(model.classes[0].derived, (1..=COUNT).collect::<Vec<_>>());
    assert!(work <= 16 * COUNT as u64, "{work} steps linking derived");

    let mut functions = Vec::new();
    for index in 0..COUNT as u64 {
        functions.push((0x1000 + index, "_ZN4BaseC1Ev".to_owned()));
        functions.push((0x10_0000 + index, "_ZN4BaseD1Ev".to_owned()));
        functions.push((0x20_0000 + index, "_ZN4Base3runEv".to_owned()));
    }
    // A symbol table may name one address twice.
    functions.push((0x1000, "_ZN4BaseC2Ev".to_owned()));
    functions.push((0x10_0000, "_ZN4BaseD2Ev".to_owned()));
    functions.push((0x20_0000, "_ZN4Base3runEv".to_owned()));
    let symbols = Symbols {
        data: HashMap::new(),
        imports: HashMap::new(),
        functions,
        starts: Default::default(),
    };
    SCAN_WORK.with(|work| work.set(0));
    itanium::symbol_members(&symbols, &mut model);
    itanium::symbol_members(&symbols, &mut model);
    let work = SCAN_WORK.with(std::cell::Cell::get);
    let base = &model.classes[0];
    assert_eq!(base.constructors.len(), COUNT);
    assert_eq!(base.destructors.len(), COUNT);
    assert_eq!(base.methods.len(), COUNT);
    assert_eq!(base.constructors[0], (0x1000, Source::Symbol));
    assert_eq!(base.methods[1].0, 0x20_0001);
    assert!(work <= 64 * COUNT as u64, "{work} steps linking members");
}

/// The class a parameter points to when callers pass several: the most
/// derived class each of them is at offset 0 of; a pointer into a second
/// base counts as one to that base; unrelated classes give none.
#[test]
fn callers_classes_meet_in_their_most_derived_shared_base() {
    let mut model = model();
    // Cat: Animal; Named; Collie: Dog, Named (at 0x10).
    model.classes.push(class("Cat", &[("Animal", false)]));
    model.classes.push(class("Named", &[]));
    let mut collie = class("Collie", &[("Dog", false), ("Named", false)]);
    collie.bases[1].offset = 0x10;
    model.classes.push(collie);
    model.finish();
    let id = |name: &str| model.class(name).unwrap();
    let set = |items: &[(&str, i64)]| -> BTreeSet<(usize, i64)> {
        items.iter().map(|&(name, at)| (id(name), at)).collect()
    };
    let common = |items: &[(&str, i64)]| propagate::common_class(&model, &set(items));
    assert_eq!(common(&[("Dog", 0)]), Some((id("Dog"), 0)));
    // One pointer into a second base keeps its offset.
    assert_eq!(common(&[("Collie", 0x10)]), Some((id("Collie"), 0x10)));
    assert_eq!(common(&[("Dog", 0), ("Puppy", 0)]), Some((id("Dog"), 0)));
    assert_eq!(common(&[("Puppy", 0), ("Cat", 0)]), Some((id("Animal"), 0)));
    assert_eq!(common(&[("Collie", 0), ("Puppy", 0)]), Some((id("Dog"), 0)));
    // Named at 0x10 of a Collie, and a Named.
    assert_eq!(
        common(&[("Collie", 0x10), ("Named", 0)]),
        Some((id("Named"), 0))
    );
    assert_eq!(common(&[("Cat", 0), ("Named", 0)]), None);
    // Nothing is placed at 0x8 of a Collie.
    assert_eq!(common(&[("Collie", 0x8), ("Dog", 0)]), None);

    // `this` of a method: the class the other holders derive from, else
    // the base all of them place where the table's subobject starts.
    let (cat, collie, named) = (id("Cat"), id("Collie"), id("Named"));
    model.vtables.push(table(0x5000, cat, &[0x1030, 0x1020]));
    let mut second = table(0x6010, collie, &[0x1040]);
    second.offset = 0x10;
    model.vtables.push(second);
    model.vtables.push(table(0x7000, named, &[0x1040, 0x1050]));
    model.vtables.push(table(0x7100, cat, &[0x1050]));
    model.finish();
    let id = |name: &str| model.class(name).unwrap();
    let method = |entry| virtual_calls::method_class_of(&model, entry, None);
    assert_eq!(method(0x1020), Some((id("Animal"), 0)));
    assert_eq!(method(0x1010), Some((id("Dog"), 0)));
    // A Puppy's and a Cat's table: both are Animals.
    assert_eq!(method(0x1030), Some((id("Animal"), 0)));
    assert_eq!(
        virtual_calls::is_shared_base(&model, 0x1030, id("Animal")),
        Some(2)
    );
    // Named defines it, and a Collie holds it for its Named at 0x10.
    assert_eq!(method(0x1040), Some((id("Named"), 0)));
    // A Named and a Cat share nothing.
    assert_eq!(method(0x1050), None);
    assert_eq!(
        virtual_calls::holder_classes(&model, 0x1050).map(|classes| classes.len()),
        Some(2)
    );
}

#[test]
fn a_slot_no_base_has_fixes_the_static_type_only_with_the_hierarchy_read() {
    use super::persist::{CallsRecord, RecordedCall};
    use super::present::own_slot_call;
    let call = |slot: usize, class: &str| RecordedCall {
        site: 0x5000 + slot as u64,
        slot,
        name: String::new(),
        target: None,
        row: serde_json::json!({"basis": "callers", "parameter": 1, "class": class}),
        line: None,
        copies: Vec::new(),
    };
    let record = |calls: Vec<RecordedCall>| CallsRecord {
        calls,
        ..CallsRecord::default()
    };
    let mut model = model();
    for class in &mut model.classes {
        class.kind = Some("si_class");
    }
    // Animal's table has two slots: slot 1 may be called through an Animal.
    assert_eq!(
        own_slot_call(&model, &record(vec![call(1, "Dog")]), 1, "Dog"),
        None
    );
    // Dog's table (sorted second) has a third slot of its own.
    let mut longer = model.clone();
    assert_eq!(longer.vtables[1].address, 0x3000);
    longer.vtables[1].slots.push(SlotTarget::Code(0x1040));
    let dog = record(vec![call(2, "Dog"), call(1, "Dog")]);
    assert_eq!(own_slot_call(&longer, &dog, 1, "Dog"), Some(2));
    // A call through another parameter says nothing of this one.
    assert_eq!(own_slot_call(&longer, &dog, 2, "Dog"), None);
    // Animal has no base: any slot of its own is its own.
    let animal = record(vec![call(0, "Animal")]);
    assert_eq!(own_slot_call(&model, &animal, 1, "Animal"), Some(0));
    // A class whose hierarchy was not read may have bases nobody listed.
    let mut unread = model.clone();
    unread.classes[0].kind = None;
    assert_eq!(own_slot_call(&unread, &animal, 1, "Animal"), None);
    assert_eq!(own_slot_call(&unread, &dog, 1, "Dog"), None);
    // Bases left unread.
    let mut partial = longer.clone();
    partial.classes[1].bases_partial = true;
    assert_eq!(own_slot_call(&partial, &dog, 1, "Dog"), None);
}
