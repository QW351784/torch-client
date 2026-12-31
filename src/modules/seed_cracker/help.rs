use std::sync::Arc;

use seedcrack::{Dimension, FinderKind, Yields};

use crate::modules::registry::commands as prefix_setting;
use crate::modules::store;
use crate::play::dialog::{ActionButton, AfterAction, Body, Dialog, Kind};
use crate::session::SharedMutex;
use crate::text::{AQUA, GRAY, Span, WHITE, YELLOW};

const WIDTH: f32 = 320.0;

fn line(text: impl Into<String>, rgb: u32) -> Body {
    Body::Plain {
        contents: vec![Span::colored(text, rgb)],
        width: WIDTH,
    }
}

fn structures(dim: Dimension, keep: impl Fn(bool) -> bool) -> String {
    let mut list: Vec<(f64, &str)> = FinderKind::ALL
        .into_iter()
        .filter(|k| k.dimension() == dim)
        .filter_map(|k| match k.yields() {
            Yields::Structure(set) if keep(set.placement().liftable()) => {
                Some((set.placement().expected_bits(), super::finder_label(k)))
            }
            _ => None,
        })
        .collect();
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    list.iter()
        .map(|(bits, name)| format!("{name} ~{bits:.1}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn decorations() -> String {
    FinderKind::ALL
        .into_iter()
        .filter(|k| matches!(k.yields(), Yields::Decorator(_)))
        .map(FinderKind::name)
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn show(shared: &SharedMutex) {
    let lift = seedcrack::cracker::LIFT_COUNT;
    let body = vec![
        // en: Explore with the module on. Finds are read as chunks load and the seed is worked out by itself; the HUD panel shows how far along it is. The numbers are bits: how much one find narrows the seed.
        line(crate::lang::tr!("seed_cracker.help.intro"), GRAY),
        // en: Key finds, you need %s:
        line(crate::lang::trf!("seed_cracker.help.key", lift), YELLOW),
        line(structures(Dimension::Overworld, |liftable| liftable), GRAY),
        // en: Extra finds, they add bits but are not key:
        line(crate::lang::tr!("seed_cracker.help.extra"), AQUA),
        line(structures(Dimension::Overworld, |liftable| !liftable), GRAY),
        // en: The End:
        line(crate::lang::tr!("seed_cracker.help.end"), AQUA),
        // en: Fly past the obsidian pillars near the centre, then find end cities until the bar fills. This route needs no key finds.
        line(crate::lang::tr!("seed_cracker.help.end_route"), GRAY),
        // en: Decorations, only needed when the server hides its seed:
        line(crate::lang::tr!("seed_cracker.help.decorations"), AQUA),
        line(decorations(), GRAY),
        // en: Bedrock:
        line(crate::lang::tr!("seed_cracker.help.bedrock"), AQUA),
        // en: The bedrock at the bottom and top of the Nether gives the low 48 bits of the seed with no structures. The Overworld's bedrock or the server's hashed seed gives the rest. It is read by itself as chunks load; the Bedrock setting turns it off.
        line(crate::lang::tr!("seed_cracker.help.nether"), GRAY),
        line(
            // en: If bedrock and structures point at different seeds, chat asks which to trust: %1$scracker trust bedrock, %1$scracker trust structures, or %1$scracker clear.
            crate::lang::trf!(
                "seed_cracker.help.trust",
                store().text(prefix_setting::PREFIX)
            ),
            GRAY,
        ),
        // en: Once found, the seed appears in chat: click it to copy.
        line(crate::lang::tr!("seed_cracker.help.copy"), GRAY),
    ];
    // en: Seed Cracker
    let title = vec![Span::colored(crate::lang::tr!("seed_cracker.title"), AQUA)];
    let dialog = Dialog {
        title: title.clone(),
        external_title: title,
        can_close_with_escape: true,
        after_action: AfterAction::Close,
        body,
        inputs: Vec::new(),
        kind: Kind::Simple {
            actions: vec![ActionButton {
                label: vec![Span::colored(
                    // en: Done
                    crate::lang::tr!("seed_cracker.help.done"),
                    WHITE,
                )],
                tooltip: None,
                width: 150.0,
                action: None,
            }],
        },
    };
    shared.lock().unwrap().session.dialog_show = Some(Arc::new(dialog));
}
