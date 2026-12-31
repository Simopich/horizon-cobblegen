//! Five-tier automatic cobblestone generator (`MIT`, pure `horizon-mod-api`).

use mod_api::{
    AnalogOutputEvent, Block, BlockEntityPart, BlockEntityTickEvent, BlockEntityTickPostEvent,
    BlockEntityTicksEvent, BlockPart, BlocksEvent, ClientHost, Compound, Direction, Flow, Hooks,
    Host, HostTransaction, ITEMS, InteractionResult, ItemStack, LevelHost, MenuQuickMoveEvent,
    ModContainer, Registrar, RegistrationContext, Screen, ScreenDrawEvent, ScreenEvent,
    ScreenTooltipEvent, ServerHost, Tag, UseItemOnEvent, UseWithoutItemEvent, move_resources,
};

pub const TIERS: &[(&str, &str, u32, u32)] = &[
    ("tier_1", "Cobble Gen (Tier 1)", 40, 1),
    ("tier_2", "Cobble Gen (Tier 2)", 20, 1),
    ("tier_3", "Cobble Gen (Tier 3)", 10, 1),
    ("tier_4", "Cobble Gen (Tier 4)", 4, 1),
    ("tier_5", "Cobble Gen (Tier 5)", 1, 1),
];

const DATA_TIMER: usize = 0;
const DATA_INTERVAL: usize = 1;
const DATA_AMOUNT: usize = 2;
const DATA_TIER_INDEX: usize = 3;
const DATA_LEN: usize = 4;

const NBT_STORED: &str = "cg_stored";

pub fn tier_spec(block_id: &str) -> Option<(usize, &'static str, u32, u32)> {
    let short = block_id.strip_prefix("cobblegen:")?;
    TIERS
        .iter()
        .enumerate()
        .find(|(_, (id, _, _, _))| *id == short)
        .map(|(idx, (_, name, interval, amount))| (idx, *name, *interval, *amount))
}

fn ensure_data(data: &mut Vec<i32>) {
    if data.len() < DATA_LEN {
        data.resize(DATA_LEN, 0);
    }
}

fn read_cobble_count(items: &[Option<ItemStack>]) -> u32 {
    items.first().and_then(|s| s.as_ref()).map_or(0, ItemStack::count)
}

fn write_open_waila_nbt(
    nbt: &mut Compound,
    tier_name: &str,
    stored: u32,
    interval: u32,
    amount: u32,
) {
    let mut ow = Compound::new();
    let rate = (amount as f32 * 20.0) / interval.max(1) as f32;
    ow.insert(
        "lines".into(),
        Tag::List(vec![
            Tag::String(tier_name.into()),
            Tag::String(format!("Rate: {rate:.1}/s").as_str().into()),
        ]),
    );
    let mut bar = Compound::new();
    bar.insert("label".into(), Tag::String("Cobblestone".into()));
    bar.insert("value".into(), Tag::Int(stored.min(64) as i32));
    bar.insert("max".into(), Tag::Int(64));
    bar.insert("color".into(), Tag::String("#9E9E9E".into()));
    ow.insert("bar".into(), Tag::Compound(bar));
    nbt.insert("open_waila".into(), Tag::Compound(ow));
}

pub struct CobbleGenPart;

#[mod_api::horizon_part]
impl BlockPart for CobbleGenPart {
    fn analog_output(&self, level: &dyn LevelHost, event: &mut AnalogOutputEvent) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if let Some(nbt) = level.block_entity_data_at(pos) {
            let stored = match nbt.get(&NBT_STORED.into()) {
                Some(Tag::Int(n)) => (*n).max(0),
                _ => 0,
            };
            event.output = ((stored * 15) / 64).clamp(0, 15);
        }
    }

    fn use_without_item(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        let player = host.player(event.click.player)?;
        let level = player.level(host)?;
        let be = host.block_entity(level, event.click.pos)?;
        let _ = player.open_menu(host, be);
        Some(InteractionResult::Consume)
    }

    fn use_item_on(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseItemOnEvent<'_>,
    ) -> Option<InteractionResult> {
        let player = host.player(event.click.player)?;
        let level = player.level(host)?;
        let be = host.block_entity(level, event.click.pos)?;
        let _ = player.open_menu(host, be);
        Some(InteractionResult::Consume)
    }
}

#[mod_api::horizon_part]
impl BlockEntityPart for CobbleGenPart {
    fn block_entity_ticks(&self, _host: &dyn Host, event: &mut BlockEntityTicksEvent<'_>) {
        event.ticks = true;
    }

    fn block_entity_tick(&self, host: &mut dyn ServerHost, event: &mut BlockEntityTickEvent<'_>) {
        let dim = host.dimension();
        let Some(block_id) = host
            .level(dim)
            .and_then(|l| l.block(host, event.pos))
            .map(|b| b.id(host))
        else {
            return;
        };
        let Some((tier_idx, tier_name, interval, amount)) = tier_spec(&block_id) else {
            return;
        };

        ensure_data(&mut event.entity.data);
        if event.entity.items.is_empty() {
            event.entity.items.resize(1, None);
        }

        event.entity.data[DATA_INTERVAL] = interval as i32;
        event.entity.data[DATA_AMOUNT] = amount as i32;
        event.entity.data[DATA_TIER_INDEX] = tier_idx as i32;

        let prev_stored = match event.entity.nbt.get(&NBT_STORED.into()) {
            Some(Tag::Int(n)) => Some((*n).max(0) as u32),
            _ => None,
        };
        let cur = read_cobble_count(&event.entity.items);
        if cur >= 64 {
            event.entity.data[DATA_TIMER] = interval as i32;
            event.entity.nbt.insert(NBT_STORED.into(), Tag::Int(cur as i32));
            if prev_stored != Some(cur) || !event.entity.nbt.contains_key(&"open_waila".into()) {
                write_open_waila_nbt(&mut event.entity.nbt, tier_name, cur, interval, amount);
            }
            return;
        }

        let next_t = event.entity.data[DATA_TIMER].saturating_add(1);
        if next_t >= interval as i32 {
            event.entity.data[DATA_TIMER] = 0;
            if let Ok(ident) = mod_api::Identifier::parse("minecraft:cobblestone")
                && let Some(key) = host.item_key(&ident)
            {
                let next_count = (cur + amount).min(64);
                if let Some(existing) = event.entity.items[0].as_mut() {
                    let _ = existing.set_count(next_count);
                } else {
                    event.entity.items[0] = ItemStack::new(key, next_count);
                }
            }
        } else {
            event.entity.data[DATA_TIMER] = next_t;
        }

        let final_count = read_cobble_count(&event.entity.items);
        event
            .entity
            .nbt
            .insert(NBT_STORED.into(), Tag::Int(final_count as i32));
        if prev_stored != Some(final_count) || !event.entity.nbt.contains_key(&"open_waila".into()) {
            write_open_waila_nbt(&mut event.entity.nbt, tier_name, final_count, interval, amount);
        }
    }

    fn block_entity_tick_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut BlockEntityTickPostEvent<'_>,
    ) {
        let Some(pos) = event.entity.position(host) else {
            return;
        };
        let Some(level) = event.entity.level(host) else {
            return;
        };
        let above = [pos[0], pos[1] + 1, pos[2]];
        let from = level.capability(host, &ITEMS, pos, Some(Direction::Up));
        let to = level.capability(host, &ITEMS, above, Some(Direction::Down));
        if let (Some(from_cap), Some(to_cap)) = (from, to) {
            let _ = host.transaction(|host, tx| {
                move_resources(host, &from_cap, &to_cap, |_| true, 64, tx)
            });
        }
    }

    fn screen(&self, _host: &dyn Host, _event: &mut ScreenEvent<'_>) -> Option<Screen> {
        Some(Screen {
            width: 176.0,
            height: 150.0,
            slots: vec![Some([80.0, 35.0])],
            inventory_x: 8.0,
            inventory_y: 68.0,
            own_labels: true,
            own_background: false,
            recipe_book: None,
            recipe_book_toggle: None,
        })
    }

    fn screen_draw(&self, _host: &dyn ClientHost, event: &mut ScreenDrawEvent<'_>) {
        let [ox, oy] = event.origin;
        let idx = event.data.get(DATA_TIER_INDEX).copied().unwrap_or(0).clamp(0, 4) as usize;
        let (_, name, _, _) = TIERS[idx];
        let timer = event.data.get(DATA_TIMER).copied().unwrap_or(0).max(0);
        let interval = event.data.get(DATA_INTERVAL).copied().unwrap_or(40).max(1);
        let frac = (timer as f32 / interval as f32).clamp(0.0, 1.0);

        event.draw.text(name, [ox + 8.0, oy + 6.0], 0xFF40_4040, false);
        event
            .draw
            .text("Inventory", [ox + 8.0, oy + 56.0], 0xFF40_4040, false);

        event
            .draw
            .fill([ox + 58.0, oy + 23.0, 60.0, 6.0], 0xFF37_3737);
        event
            .draw
            .fill([ox + 59.0, oy + 24.0, 58.0, 4.0], 0xFF1E_1E1E);
        let pw = (58.0 * frac).round();
        if pw > 0.0 {
            event
                .draw
                .fill([ox + 59.0, oy + 24.0, pw, 4.0], 0xFF4C_AF50);
        }
    }

    fn screen_tooltip(&self, _host: &dyn ClientHost, event: &mut ScreenTooltipEvent<'_>) {
        let [mx, my] = event.at;
        if (58.0..=118.0).contains(&mx) && (22.0..=30.0).contains(&my) {
            let interval = event.data.get(DATA_INTERVAL).copied().unwrap_or(40).max(1);
            let amount = event.data.get(DATA_AMOUNT).copied().unwrap_or(1).max(1);
            let rate = (amount as f32 * 20.0) / interval as f32;
            event.lines.push(format!("{rate:.1} cobblestone / sec"));
            event.lines.push("Auto-exports upward".to_owned());
        }
    }

    fn menu_quick_move(&self, _host: &mut dyn ServerHost, _event: &mut MenuQuickMoveEvent<'_>) -> Flow {
        Flow::Continue
    }
}

#[derive(Default)]
pub struct CobbleGen;

#[mod_api::horizon_mod]
impl Hooks for CobbleGen {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let ids: Vec<String> = TIERS
            .iter()
            .map(|(p, _, _, _)| format!("cobblegen:{p}"))
            .collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let be = r.block_entity_type("generator").blocks(&refs).build();
        let _ = r.block_entity_part(&be, CobbleGenPart);

        for id in &ids {
            let key = r.block_key(id);
            r.block_container(
                &key,
                ModContainer {
                    slots: 1,
                    faces: core::array::from_fn(|_| vec![0]),
                    inputs: vec![],
                    outputs: vec![0],
                    menu: Some("cobblegen:generator".to_owned()),
                },
            );
        }
    }

    fn blocks(&self, _cx: &RegistrationContext, event: &mut BlocksEvent<'_>) {
        for (path, _, _, _) in TIERS {
            let mut block = Block::new(format!("cobblegen:{path}"), "minecraft:iron_block");
            block.properties.hardness = Some(3.0);
            block.properties.explosion_resistance = Some(6.0);
            event.blocks.push(block);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_specs_are_ordered_and_faster() {
        let mut prev_interval = u32::MAX;
        for (idx, (id, _, interval, amount)) in TIERS.iter().enumerate() {
            let full = format!("cobblegen:{id}");
            let (got_idx, _, got_int, got_amt) = tier_spec(&full).expect("tier exists");
            assert_eq!(got_idx, idx);
            assert_eq!(got_int, *interval);
            assert_eq!(got_amt, *amount);
            assert!(*interval < prev_interval);
            prev_interval = *interval;
        }
        assert!(tier_spec("minecraft:stone").is_none());
    }
}
