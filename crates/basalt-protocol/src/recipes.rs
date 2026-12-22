//! The crafting recipes the client is sent, read back so the server crafts by the same list.
//! Written from Helix's protocol for 1.26.60. Only what crafting and smithing need is kept.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};
use crate::packet::Packet;

/// What a recipe slot takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ingredient {
    Empty,
    /// An item by name, any aux value at 32767.
    Item {
        name: String,
        meta: i32,
    },
    Tag(String),
    /// A Molang expression, which vanilla recipes don't use.
    Molang(String),
}

/// An item a recipe gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub id: i32,
    pub count: u16,
    pub meta: u32,
    pub block_hash: i32,
    pub user_data: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Shaped {
        width: usize,
        height: usize,
        inputs: Vec<(Ingredient, i32)>,
        symmetric: bool,
    },
    Shapeless {
        inputs: Vec<(Ingredient, i32)>,
    },
    /// The smithing table's upgrade, such as diamond to netherite.
    SmithingTransform {
        template: Ingredient,
        base: Ingredient,
        addition: Ingredient,
    },
    /// The smithing table's armour trim.
    SmithingTrim {
        template: Ingredient,
        base: Ingredient,
        addition: Ingredient,
    },
}

/// Which of CraftingData's lists a recipe goes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    Shaped,
    Shapeless,
    UserDataShapeless,
    ShapelessChemistry,
    ShapedChemistry,
    SmithingTransform,
    SmithingTrim,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    pub list: List,
    pub network_id: u32,
    pub id: String,
    /// The station it's made at, such as `crafting_table`.
    pub block: String,
    pub shape: Shape,
    pub outputs: Vec<Output>,
}

fn text(r: &mut Reader) -> Result<String> {
    Ok(String::from_utf8_lossy(&r.read_string()?).into_owned())
}

fn ingredient(r: &mut Reader) -> Result<(Ingredient, i32)> {
    let ingredient = match r.read_var_u32()? {
        0 => {
            r.read_var_i32()?; // aux
            Ingredient::Empty
        }
        1 => match text(r)?.as_str() {
            "name" => Ingredient::Item { name: text(r)?, meta: r.read_var_i32()? },
            "molang" => {
                let expression = text(r)?;
                r.read_i16_le()?;
                Ingredient::Molang(expression)
            }
            "item_tag" => {
                let tag = text(r)?;
                r.read_var_i32()?; // aux
                Ingredient::Tag(tag)
            }
            _ => return Err(Error::InvalidNbt("unknown item descriptor")),
        },
        _ => return Err(Error::InvalidNbt("unknown item descriptor variant")),
    };
    Ok((ingredient, r.read_var_i32()?))
}

fn output(r: &mut Reader) -> Result<Output> {
    let id = r.read_var_i32()?;
    let count = r.read_u16_le()?;
    let meta = r.read_var_u32()?;
    let block_hash = r.read_var_i32()?;
    let user_data = r.read_string()?;
    Ok(Output { id, count, meta, block_hash, user_data })
}

fn list<T>(r: &mut Reader, mut each: impl FnMut(&mut Reader) -> Result<T>) -> Result<Vec<T>> {
    let count = r.read_var_u32()? as usize;
    (0..count).map(|_| each(r)).collect()
}

fn unlock(r: &mut Reader) -> Result<Option<Unlock>> {
    if !r.read_bool()? {
        return Ok(None);
    }
    let context = r.read_var_i32()?;
    let items = if r.read_bool()? { list(r, ingredient)? } else { Vec::new() };
    Ok(Some(Unlock { context, items }))
}

fn shaped(r: &mut Reader) -> Result<Recipe> {
    shaped_unlocked(r).map(|(recipe, _)| recipe)
}

fn shaped_unlocked(r: &mut Reader) -> Result<(Recipe, Option<Unlock>)> {
    let id = text(r)?;
    let width = r.read_var_i32()?.max(0) as usize;
    let height = r.read_var_i32()?.max(0) as usize;
    let inputs = list(r, ingredient)?;
    let outputs = list(r, output)?;
    r.read_bytes(16)?; // uuid
    let block = text(r)?;
    r.read_var_i32()?; // priority
    let symmetric = r.read_bool()?;
    let unlock = unlock(r)?;
    let network_id = r.read_var_u32()?;
    let shape = Shape::Shaped { width, height, inputs, symmetric };
    Ok((Recipe { list: List::Shaped, network_id, id, block, shape, outputs }, unlock))
}

fn shapeless(r: &mut Reader) -> Result<Recipe> {
    shapeless_unlocked(r).map(|(recipe, _)| recipe)
}

fn shapeless_unlocked(r: &mut Reader) -> Result<(Recipe, Option<Unlock>)> {
    let id = text(r)?;
    let inputs = list(r, ingredient)?;
    let outputs = list(r, output)?;
    r.read_bytes(16)?; // uuid
    let block = text(r)?;
    r.read_var_i32()?; // priority
    let unlock = unlock(r)?;
    let network_id = r.read_var_u32()?;
    let shape = Shape::Shapeless { inputs };
    Ok((Recipe { list: List::Shapeless, network_id, id, block, shape, outputs }, unlock))
}

fn smithing(r: &mut Reader, trim: bool) -> Result<Recipe> {
    let id = text(r)?;
    let (template, _) = ingredient(r)?;
    let (base, _) = ingredient(r)?;
    let (addition, _) = ingredient(r)?;
    let outputs = if trim { Vec::new() } else { vec![output(r)?] };
    let block = text(r)?;
    let network_id = r.read_var_u32()?;
    let shape = if trim {
        Shape::SmithingTrim { template, base, addition }
    } else {
        Shape::SmithingTransform { template, base, addition }
    };
    let list = if trim { List::SmithingTrim } else { List::SmithingTransform };
    Ok(Recipe { list, network_id, id, block, shape, outputs })
}

/// Everything in a CraftingData packet: the recipes Basalt crafts by, and the parts it passes on
/// as they came (multi recipes, then potions, container changes and material reducers).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecipeBook {
    pub recipes: Vec<Recipe>,
    pub multi: Vec<Bytes>,
    pub rest: Bytes,
}

fn tagged(mut recipes: Vec<Recipe>, as_list: List) -> Vec<Recipe> {
    recipes.iter_mut().for_each(|recipe| recipe.list = as_list);
    recipes
}

/// What unlocks each shaped and shapeless recipe a CraftingData packet's body lists, by its
/// recipe id; one without a requirement is left out.
pub fn read_unlocks(body: Bytes) -> Result<Vec<(String, Unlock)>> {
    let mut r = Reader::new(body);
    let mut unlocks = list(&mut r, shaped_unlocked)?;
    unlocks.extend(list(&mut r, shapeless_unlocked)?);
    Ok(unlocks.into_iter().filter_map(|(recipe, unlock)| Some((recipe.id, unlock?))).collect())
}

/// Reads a CraftingData packet's body.
pub fn read_book(body: Bytes) -> Result<RecipeBook> {
    let mut r = Reader::new(body);
    let mut recipes = list(&mut r, shaped)?;
    recipes.extend(list(&mut r, shapeless)?);
    let multi = list(&mut r, |r| {
        let uuid = r.read_bytes(16)?;
        let network_id = r.read_var_u32()?;
        let mut raw = BytesMut::from(&uuid[..]);
        raw.write_var_u32(network_id);
        Ok(raw.freeze())
    })?;
    recipes.extend(tagged(list(&mut r, shapeless)?, List::UserDataShapeless));
    recipes.extend(tagged(list(&mut r, shapeless)?, List::ShapelessChemistry));
    recipes.extend(tagged(list(&mut r, shaped)?, List::ShapedChemistry));
    recipes.extend(list(&mut r, |r| smithing(r, false))?);
    recipes.extend(list(&mut r, |r| smithing(r, true))?);
    let rest = r.read_bytes(r.remaining())?;
    Ok(RecipeBook { recipes, multi, rest })
}

/// A brewing stand's recipes, as CraftingData carries them after the smithing ones: potion mixes
/// (input potion and aux, reagent and aux, output potion and aux), then container changes (input
/// bottle, reagent, output bottle), all by network id.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Brewing {
    pub potions: Vec<[i32; 6]>,
    pub containers: Vec<[i32; 3]>,
}

/// Reads the brewing recipes from what [`read_book`] kept past the smithing recipes.
pub fn read_brewing(rest: &Bytes) -> Result<Brewing> {
    let mut r = Reader::new(rest.clone());
    let mut six = |r: &mut Reader| -> Result<[i32; 6]> {
        let mut out = [0; 6];
        for value in &mut out {
            *value = r.read_var_i32()?;
        }
        Ok(out)
    };
    let potions = list(&mut r, &mut six)?;
    let containers = list(&mut r, |r| Ok([r.read_var_i32()?, r.read_var_i32()?, r.read_var_i32()?]))?;
    Ok(Brewing { potions, containers })
}

/// Reads a CraftingData packet's recipes.
pub fn read_recipes(body: Bytes) -> Result<Vec<Recipe>> {
    Ok(read_book(body)?.recipes)
}

fn write_ingredient(w: &mut BytesMut, (ingredient, count): &(Ingredient, i32)) {
    match ingredient {
        Ingredient::Empty => {
            w.write_var_u32(0);
            w.write_var_i32(0x7fff);
        }
        Ingredient::Item { name, meta } => {
            w.write_var_u32(1);
            w.write_string(b"name");
            w.write_string(name.as_bytes());
            w.write_var_i32(*meta);
        }
        Ingredient::Molang(expression) => {
            w.write_var_u32(1);
            w.write_string(b"molang");
            w.write_string(expression.as_bytes());
            w.write_i16_le(0);
        }
        Ingredient::Tag(tag) => {
            w.write_var_u32(1);
            w.write_string(b"item_tag");
            w.write_string(tag.as_bytes());
            w.write_var_i32(0x7fff);
        }
    }
    w.write_var_i32(*count);
}

fn write_output(w: &mut BytesMut, output: &Output) {
    w.write_var_i32(output.id);
    w.write_u16_le(output.count);
    w.write_var_u32(output.meta);
    w.write_var_i32(output.block_hash);
    w.write_string(&output.user_data);
}

fn write_recipe(w: &mut BytesMut, recipe: &Recipe) {
    w.write_string(recipe.id.as_bytes());
    let outputs = |w: &mut BytesMut| {
        w.write_var_u32(recipe.outputs.len() as u32);
        recipe.outputs.iter().for_each(|output| write_output(w, output));
    };
    match &recipe.shape {
        Shape::Shaped { width, height, inputs, symmetric } => {
            w.write_var_i32(*width as i32);
            w.write_var_i32(*height as i32);
            w.write_var_u32(inputs.len() as u32);
            inputs.iter().for_each(|input| write_ingredient(w, input));
            outputs(w);
            w.extend_from_slice(&[0; 16]);
            w.write_string(recipe.block.as_bytes());
            w.write_var_i32(0); // priority
            w.write_bool(*symmetric);
            w.write_bool(false); // unlock requirement
        }
        Shape::Shapeless { inputs } => {
            w.write_var_u32(inputs.len() as u32);
            inputs.iter().for_each(|input| write_ingredient(w, input));
            outputs(w);
            w.extend_from_slice(&[0; 16]);
            w.write_string(recipe.block.as_bytes());
            w.write_var_i32(0); // priority
            w.write_bool(false); // unlock requirement
        }
        Shape::SmithingTransform { template, base, addition }
        | Shape::SmithingTrim { template, base, addition } => {
            for slot in [template, base, addition] {
                write_ingredient(w, &(slot.clone(), 1));
            }
            if matches!(recipe.shape, Shape::SmithingTransform { .. })
                && let Some(output) = recipe.outputs.first()
            {
                write_output(w, output);
            }
            w.write_string(recipe.block.as_bytes());
        }
    }
    w.write_var_u32(recipe.network_id);
}

/// What unlocks a recipe in the recipe book: a context (1 always, 2 in water, 3 with many
/// items) or, at 0, having one of the items.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Unlock {
    pub context: i32,
    pub items: Vec<(Ingredient, i32)>,
}

/// A recipe as CraftingData lists it, with its unlock requirement and priority.
pub fn write_full(w: &mut BytesMut, recipe: &Recipe, unlock: Option<&Unlock>, priority: i32) {
    let mut plain = BytesMut::new();
    write_recipe(&mut plain, recipe);
    if !matches!(recipe.shape, Shape::Shaped { .. } | Shape::Shapeless { .. }) {
        w.extend_from_slice(&plain);
        return;
    }
    // Up to the priority, the unlock flag and the network id the plain form is right; those
    // are written again here.
    let tail = 1 + varint_len(recipe.network_id as u64) + 1 + usize::from(matches!(recipe.shape, Shape::Shaped { .. }));
    let head = plain.len() - tail;
    w.extend_from_slice(&plain[..head]);
    w.write_var_i32(priority);
    if let Shape::Shaped { symmetric, .. } = recipe.shape {
        w.write_bool(symmetric);
    }
    match unlock {
        None => w.write_bool(false),
        Some(unlock) => {
            w.write_bool(true);
            w.write_var_i32(unlock.context);
            w.write_bool(unlock.context == 0);
            if unlock.context == 0 {
                w.write_var_u32(unlock.items.len() as u32);
                unlock.items.iter().for_each(|item| write_ingredient(w, item));
            }
        }
    }
    w.write_var_u32(recipe.network_id);
}

fn varint_len(mut value: u64) -> usize {
    let mut len = 1;
    while value >= 0x80 {
        value >>= 7;
        len += 1;
    }
    len
}

/// A CraftingData body with recipes added to its shaped, shapeless and smithing lists, the rest
/// kept byte for byte but for network ids from `from` on, which move up by `by` to make room,
/// as BDS numbers a pack's recipes before the ones its code adds. Each extra is an already
/// written recipe ([`write_full`]) and its list.
pub fn splice_book(body: &Bytes, extra: &[(List, Bytes)], from: u32, by: u32) -> Result<Bytes> {
    let mut r = Reader::new(body.clone());
    let at = |r: &Reader| body.len() - r.remaining();
    let mut out = BytesMut::new();
    let copy_list = |r: &mut Reader, out: &mut BytesMut, list_kind: Option<List>, each: &mut dyn FnMut(&mut Reader) -> Result<u32>| -> Result<()> {
        let count = r.read_var_u32()?;
        let added: Vec<&Bytes> = extra.iter().filter(|(kind, _)| Some(*kind) == list_kind).map(|(_, raw)| raw).collect();
        out.write_var_u32(count + added.len() as u32);
        for _ in 0..count {
            let start = at(r);
            let id = each(r)?;
            let end = at(r);
            // The network id is each entry's last field.
            out.extend_from_slice(&body[start..end - varint_len(u64::from(id))]);
            out.write_var_u32(if id >= from { id + by } else { id });
        }
        added.into_iter().for_each(|raw| out.extend_from_slice(raw));
        Ok(())
    };
    let id = |recipe: Recipe| recipe.network_id;
    copy_list(&mut r, &mut out, Some(List::Shaped), &mut |r| shaped(r).map(id))?;
    copy_list(&mut r, &mut out, Some(List::Shapeless), &mut |r| shapeless(r).map(id))?;
    copy_list(&mut r, &mut out, None, &mut |r| {
        r.read_bytes(16)?;
        r.read_var_u32()
    })?;
    copy_list(&mut r, &mut out, None, &mut |r| shapeless(r).map(id))?;
    copy_list(&mut r, &mut out, None, &mut |r| shapeless(r).map(id))?;
    copy_list(&mut r, &mut out, None, &mut |r| shaped(r).map(id))?;
    copy_list(&mut r, &mut out, Some(List::SmithingTransform), &mut |r| smithing(r, false).map(id))?;
    copy_list(&mut r, &mut out, Some(List::SmithingTrim), &mut |r| smithing(r, true).map(id))?;
    out.extend_from_slice(&body[at(&r)..]);
    Ok(out.freeze())
}

/// A CraftingData body for a book, telling the client to drop the recipes it had.
pub fn write_book(book: &RecipeBook) -> Bytes {
    let mut w = BytesMut::new();
    let write_list = |w: &mut BytesMut, list: List| {
        let recipes: Vec<&Recipe> =
            book.recipes.iter().filter(|recipe| recipe.list == list).collect();
        w.write_var_u32(recipes.len() as u32);
        recipes.into_iter().for_each(|recipe| write_recipe(w, recipe));
    };
    write_list(&mut w, List::Shaped);
    write_list(&mut w, List::Shapeless);
    w.write_var_u32(book.multi.len() as u32);
    book.multi.iter().for_each(|raw| w.extend_from_slice(raw));
    write_list(&mut w, List::UserDataShapeless);
    write_list(&mut w, List::ShapelessChemistry);
    write_list(&mut w, List::ShapedChemistry);
    write_list(&mut w, List::SmithingTransform);
    write_list(&mut w, List::SmithingTrim);
    if let Some((_, rest)) = book.rest.split_last() {
        w.extend_from_slice(rest);
    }
    w.write_bool(true); // clear the recipes the client had
    w.freeze()
}

/// A CraftingData packet with a book written by [`write_book`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftingDataPacket(pub Bytes);

impl Wire for CraftingDataPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(<Self as Packet>::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.extend_from_slice(&self.0);
    }
}

impl Packet for CraftingDataPacket {
    const ID: u32 = 52;
    const NAME: &'static str = "CraftingDataPacket";
}

/// The armour trim patterns and materials, which the smithing table needs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrimDataPacket {
    /// Each pattern's template item and id.
    pub patterns: Vec<(String, String)>,
    /// Each material's id, colour code and item.
    pub materials: Vec<(String, String, String)>,
}

impl crate::codec::Wire for TrimDataPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(<Self as crate::packet::Packet>::NAME))
    }

    fn encode(&self, w: &mut bytes::BytesMut) {
        use crate::codec::WriteExt;
        w.write_var_u32(self.patterns.len() as u32);
        for (item, id) in &self.patterns {
            w.write_string(item.as_bytes());
            w.write_string(id.as_bytes());
        }
        w.write_var_u32(self.materials.len() as u32);
        for (id, colour, item) in &self.materials {
            w.write_string(id.as_bytes());
            w.write_string(colour.as_bytes());
            w.write_string(item.as_bytes());
        }
    }
}

impl crate::packet::Packet for TrimDataPacket {
    const ID: u32 = 302;
    const NAME: &'static str = "TrimDataPacket";
}
