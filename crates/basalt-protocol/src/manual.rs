//! Packets the schema can't fully describe, so they're written by hand. Layouts are checked
//! against gophertunnel, which is known to work with real clients.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};
use crate::generated::enums::player_auth_input_data;
use crate::generated::{BlockPos, GAME_VERSION, StructureSettings};
use crate::inventory::{StackRequest, UseItemOn, item_interaction};
use crate::nbt::Nbt;
use crate::packet::Packet;

macro_rules! encode_only {
    () => {
        fn decode(_: &mut Reader) -> Result<Self> {
            Err(Error::EncodeOnly(Self::NAME))
        }
    };
}

/// Values of [`ResourcePackClientResponsePacket::response`].
pub mod pack_response {
    pub const CANCEL: u32 = 0;
    pub const DOWNLOADING: u32 = 1;
    pub const DOWNLOAD_FINISHED: u32 = 2;
    pub const STACK_FINISHED: u32 = 3;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResourcePackClientResponsePacket {
    pub response: u32,
    /// The packs to send, as `uuid_version`, when the response is [`pack_response::DOWNLOADING`].
    pub packs: Vec<Bytes>,
}

/// The name written after each response, as gophertunnel's `resourcePackResponseToString`.
const PACK_RESPONSE_NAMES: [&str; 4] =
    ["cancel", "downloading", "downloadingfinished", "resourcepackstackfinished"];

impl Wire for ResourcePackClientResponsePacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let response = r.read_var_u32()?;
        let mut packs = Vec::new();
        if response == pack_response::DOWNLOADING {
            r.read_string()?;
            let count = r.read_var_u32()? as usize;
            packs = r.read_vec(count, |r| r.read_string())?;
        }
        r.take_rest();
        Ok(Self { response, packs })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.response);
        let name = PACK_RESPONSE_NAMES.get(self.response as usize).copied().unwrap_or_default();
        w.write_string(name.as_bytes());
        if self.response == pack_response::DOWNLOADING {
            w.write_var_u32(self.packs.len() as u32);
            for pack in &self.packs {
                w.write_string(pack);
            }
        }
    }
}

impl Packet for ResourcePackClientResponsePacket {
    const ID: u32 = 8;
    const NAME: &'static str = "ResourcePackClientResponsePacket";
}

/// The settings Basalt varies. Everything else in the packet is fixed in `encode`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StartGamePacket {
    pub entity_id: i64,
    pub runtime_id: u64,
    pub game_mode: i32,
    pub position: [f32; 3],
    pub world_game_mode: i32,
    pub pitch: f32,
    pub yaw: f32,
    pub seed: i64,
    /// The dimension the player starts in, by BDS's number.
    pub dimension: i32,
    pub difficulty: i32,
    pub spawn: [i32; 3],
    pub generator: i32,
    pub permissions: u8,
    /// The chunk radius the server ticks around the player, BDS's `tick-distance`.
    pub chunk_tick_range: i32,
    pub level_name: Bytes,
    /// The player's enchanting seed, which the table's options come from.
    pub enchantment_seed: i32,
    /// The world's id, its folder name on BDS.
    pub level_id: Bytes,
    /// The world's time of day counter, which the client holds while the day cycle is stopped.
    pub day_cycle_stop_time: i32,
    /// The level's current tick.
    pub current_tick: i64,
    pub correlation_id: Bytes,
    /// The encoded block list, including its length. Empty means no blocks.
    pub block_definitions: Bytes,
    /// The server's block type registry checksum, which the client checks its own against.
    pub block_registry_checksum: u64,
    pub game_rules: Vec<GameRule>,
    /// Clients may generate the look of chunks the server hasn't sent.
    pub client_side_generation: bool,
    pub texture_packs_required: bool,
    /// The world's experiments turned on, by their `level.dat` names.
    pub experiments: Vec<Bytes>,
    /// The game version the world plays as, its `level.dat`'s `baseGameVersion`.
    pub base_game_version: Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleValue {
    Bool(bool),
    Int(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameRule {
    pub name: &'static str,
    pub value: RuleValue,
}

impl GameRule {
    fn encode(&self, w: &mut BytesMut) {
        w.write_string(self.name.as_bytes());
        w.write_bool(true); // players may change it
        match self.value {
            RuleValue::Bool(value) => {
                w.write_var_u32(1);
                w.write_bool(value);
            }
            RuleValue::Int(value) => {
                w.write_var_u32(2);
                w.write_u32_le(value);
            }
        }
    }
}

/// Game rules that changed while the world runs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GameRulesChangedPacket {
    pub rules: Vec<GameRule>,
}

impl Wire for GameRulesChangedPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.rules.len() as u32);
        self.rules.iter().for_each(|rule| rule.encode(w));
    }
}

impl Packet for GameRulesChangedPacket {
    const ID: u32 = 72;
    const NAME: &'static str = "GameRulesChangedPacket";
}

impl Wire for StartGamePacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        let version = GAME_VERSION.as_bytes();

        w.write_var_i64(self.entity_id);
        w.write_var_u64(self.runtime_id);
        w.write_var_i32(self.game_mode);
        self.position.iter().for_each(|&v| w.write_f32(v));
        w.write_f32(self.pitch);
        w.write_f32(self.yaw);

        w.write_i64_le(self.seed);
        w.write_i16_le(0); // spawn biome type
        // The spawn biome as BDS's LevelSettings from a level's data has it (0xCDD5700).
        w.write_string(b"minecraft:plains");
        w.write_var_i32(self.dimension);
        w.write_var_i32(self.generator);
        w.write_var_i32(self.world_game_mode);
        w.write_bool(false); // hardcore
        w.write_var_i32(self.difficulty);
        self.spawn.iter().for_each(|&v| w.write_var_i32(v));
        w.write_bool(true); // achievements disabled
        w.write_var_i32(0); // editor world type
        w.write_bool(false); // created in editor
        w.write_bool(false); // exported from editor
        w.write_i8(0); // editor migration version
        w.write_var_i32(self.day_cycle_stop_time);
        w.write_var_u32(0); // education offer
        w.write_bool(false); // education features
        w.write_string(b""); // education product id
        w.write_f32(0.0); // rain
        w.write_f32(0.0); // lightning
        w.write_bool(false); // confirmed platform locked content
        w.write_bool(true); // multiplayer
        // LAN broadcast on and Xbox Live and platform broadcast 3, as BDS 1.26.60 sent them with
        // LAN visibility off and a level.dat of 0 for both intents (client probe sa/sg3).
        w.write_bool(true);
        w.write_var_i32(3);
        w.write_var_i32(3);
        w.write_bool(true); // commands enabled
        w.write_bool(self.texture_packs_required);
        w.write_var_u32(self.game_rules.len() as u32);
        self.game_rules.iter().for_each(|rule| rule.encode(w));
        w.write_u32_le(self.experiments.len() as u32);
        for name in &self.experiments {
            w.write_string(name);
            w.write_bool(true);
        }
        w.write_bool(!self.experiments.is_empty()); // experiments previously toggled
        w.write_bool(false); // bonus chest
        w.write_bool(false); // start with map
        w.write_u8(self.permissions);
        w.write_i32_le(self.chunk_tick_range);
        // Locked packs, world templates, gamertags only (on, as BDS sends it), skin and emote
        // restrictions.
        for flag in 0..10 {
            w.write_bool(flag == 3);
        }
        w.write_string(&self.base_game_version);
        w.write_i32_le(16); // limited world width
        w.write_i32_le(16); // limited world depth
        w.write_bool(false); // new nether, as BDS 1.26.60 sends it
        w.write_string(b""); // education button name
        w.write_string(b""); // education link
        w.write_bool(false); // forced experimental gameplay is absent
        w.write_u8(0); // chat restriction
        w.write_bool(false); // disable player interactions
        w.write_var_i32(0); // editor connection policy
        w.write_bool(false); // anonymous block drops in editor

        w.write_string(&self.level_id);
        w.write_string(&self.level_name);
        w.write_string(b"00000000-0000-0000-0000-000000000000"); // template content identity
        w.write_bool(false); // trial
        w.write_var_i32(40); // movement rewind history
        w.write_bool(true); // server authoritative block breaking
        w.write_i64_le(self.current_tick);
        w.write_var_i32(self.enchantment_seed);
        match self.block_definitions.is_empty() {
            true => w.write_var_u32(0),
            false => w.extend_from_slice(&self.block_definitions),
        }
        w.write_string(&self.correlation_id);
        w.write_bool(true); // server authoritative inventory
        w.write_string(version);
        Nbt::EMPTY.encode(w); // player properties
        w.write_u64_le(self.block_registry_checksum);
        w.extend_from_slice(&[0; 16]); // world template id
        w.write_bool(self.client_side_generation);
        w.write_bool(true); // block network ids are hashes
        // Server-authoritative sound, as BDS sends it: the server sends the sounds of item uses,
        // spawning and the like to the player who made them too.
        w.write_bool(true);
        // Server join info, there with none of its parts (gathering, store entry point, presence
        // and, since 1.26.70, managed chat), as BDS sends it.
        w.write_bool(true);
        (0..4).for_each(|_| w.write_bool(false));
        for _ in 0..4 {
            w.write_string(b""); // telemetry: server, scenario, world and owner ids
        }
    }
}

impl Packet for StartGamePacket {
    const ID: u32 = 11;
    const NAME: &'static str = "StartGamePacket";
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LevelChunkPacket {
    pub x: i32,
    pub z: i32,
    pub dimension: i32,
    pub sub_chunk_count: u32,
    /// For a client with a blob cache, the hash of each sub-chunk and then of the biomes, which
    /// `data` then leaves out.
    pub blobs: Option<Vec<u64>>,
    pub data: Bytes,
}

impl Wire for LevelChunkPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i32(self.x);
        w.write_var_i32(self.z);
        w.write_var_i32(self.dimension);
        w.write_var_u32(self.sub_chunk_count);
        w.write_bool(false); // no limit: the sub-chunks are here, not asked for
        w.write_bool(self.blobs.is_some());
        let blobs = self.blobs.as_deref().unwrap_or_default();
        w.write_var_u32(blobs.len() as u32);
        blobs.iter().for_each(|&hash| w.write_u64_le(hash));
        w.write_string(&self.data);
        w.write_bool(false); // client biome update
    }
}

impl Packet for LevelChunkPacket {
    const ID: u32 = 58;
    const NAME: &'static str = "LevelChunkPacket";
}

pub const INTERACT: u32 = 33;
pub const COMMAND_REQUEST: u32 = 77;

/// A plain line of text in the player's chat, or with `object` a rawtext JSON object the client
/// puts together (`translate`, `with`), as BDS sends a script's RawMessage and `/tellraw`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawTextPacket {
    pub message: Bytes,
    pub object: bool,
}

impl Wire for RawTextPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_bool(false); // needs translation
        w.write_u8(0); // message only
        w.write_u8(if self.object { 10 } else { 0 }); // text object, or raw
        w.write_string(&self.message);
        w.write_string(b""); // xuid
        w.write_string(b""); // platform chat id
        w.write_bool(false); // filtered message
    }
}

impl Packet for RawTextPacket {
    const ID: u32 = 9;
    const NAME: &'static str = "TextPacket";
}

/// A command line the client typed, and the origin to answer it with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRequest {
    pub line: Bytes,
    pub origin: Bytes,
}

/// Reads a command request. The origin goes back to the client as it came.
pub fn command_request(body: Bytes) -> Result<CommandRequest> {
    let mut r = Reader::new(body.clone());
    let line = r.read_string()?;
    let before = r.remaining();
    r.read_string()?; // origin type
    r.read_bytes(16)?; // uuid
    r.read_string()?; // request id
    r.read_bytes(8)?; // player id
    let start = body.len() - before;
    Ok(CommandRequest { line, origin: body.slice(start..body.len() - r.remaining()) })
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandOutputPacket {
    pub origin: Bytes,
    pub success: bool,
    /// How many it went right for, BDS's `successCount`.
    pub count: u32,
    /// Each message's translation key and its parameters, which the client fills in.
    pub messages: Vec<(Bytes, Vec<Bytes>)>,
}

impl Wire for CommandOutputPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.extend_from_slice(&self.origin);
        w.write_string(b"alloutput");
        w.write_u32_le(self.count);
        w.write_var_u32(self.messages.len() as u32);
        for (key, parameters) in &self.messages {
            w.write_string(key);
            w.write_bool(self.success);
            w.write_var_u32(parameters.len() as u32);
            for parameter in parameters {
                w.write_string(parameter);
            }
            w.write_bool(false); // no raw message
        }
        w.write_bool(false); // data set
    }
}

impl Packet for CommandOutputPacket {
    const ID: u32 = 79;
    const NAME: &'static str = "CommandOutputPacket";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterKind {
    /// An index into the packet's enums.
    Enum(u32),
    /// An index into the packet's soft enums, which can change without a new packet.
    SoftEnum(u32),
    Target,
    /// A target or `*`.
    WildcardTarget,
    Int,
    /// A number or `*`.
    WildcardInt,
    Float,
    Value,
    /// A scoreboard operator such as `+=`.
    Operator,
    /// A comparison such as `<=`.
    CompareOperator,
    FilePath,
    String,
    Position,
    BlockPosition,
    /// The rest of the line.
    Message,
    RawText,
    Json,
    /// A whole command, as `/execute run` takes.
    Command,
    /// A number with the packet's suffix at this index after it, as `/xp`'s `5L`.
    Suffixed(u32),
    /// A type by BDS's own number, as its command list gives it.
    Raw(u32),
    /// The rest of `/execute`'s chain: the packet's chained subcommand at this index.
    Chained(u32),
}

impl ParameterKind {
    /// The type the client reads, numbered as gophertunnel's at this protocol.
    pub fn wire(self) -> u32 {
        const VALID: u32 = 0x10_0000;
        const ENUM: u32 = 0x20_0000;
        const SUFFIXED: u32 = 0x100_0000;
        // Helix's protocol (command.go) flags a dynamic enum's parameter the same way.
        const SOFT_ENUM: u32 = 0x400_0000;
        const CHAINED: u32 = 0x800_0000;
        // The numbers are BDS 1.26.60's, as its AvailableCommands packet sends them (helix-data
        // ba394bb's command list): a message is 68 and a whole command 90.
        match self {
            Self::Enum(index) => VALID | ENUM | index,
            Self::SoftEnum(index) => VALID | SOFT_ENUM | index,
            Self::Int => VALID | 1,
            Self::Float => VALID | 3,
            Self::Value => VALID | 4,
            Self::WildcardInt => VALID | 5,
            Self::Operator => VALID | 6,
            Self::CompareOperator => VALID | 7,
            Self::Target => VALID | 8,
            Self::WildcardTarget => VALID | 10,
            Self::FilePath => VALID | 17,
            Self::String => VALID | 56,
            Self::BlockPosition => VALID | 64,
            Self::Position => VALID | 65,
            Self::Message => VALID | 68,
            Self::RawText => VALID | 70,
            Self::Json => VALID | 74,
            Self::Command => VALID | 90,
            Self::Suffixed(index) => SUFFIXED | index,
            Self::Raw(id) => VALID | id,
            Self::Chained(index) => VALID | CHAINED | index,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandParameter {
    pub name: &'static str,
    pub kind: ParameterKind,
    pub optional: bool,
    /// Flags such as collapsing an enum to its name, as gophertunnel's `ParamOption`s.
    pub options: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandInfo {
    pub name: &'static str,
    pub description: Bytes,
    /// BDS's per-command flags, such as 128 for a command a client may run while its chat is
    /// limited.
    pub flags: u16,
    pub permission: &'static str,
    pub aliases_offset: u32,
    /// The packet's chained subcommands it takes, by index.
    pub chained: Vec<u32>,
    /// Each way of calling it.
    pub overloads: Vec<Vec<CommandParameter>>,
}

/// The commands the client can suggest. Enums are lists of indices into `enum_values`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AvailableCommandsPacket {
    pub enum_values: Vec<String>,
    pub suffixes: Vec<String>,
    pub enums: Vec<(String, Vec<u32>)>,
    /// The words chained subcommands start with, as `/execute`'s `as` and `run`.
    pub chained_values: Vec<String>,
    /// Each chained subcommand: its name, then each word's index in `chained_values` and the
    /// index of the enum it starts.
    pub chained: Vec<(String, Vec<(u32, u32)>)>,
    pub commands: Vec<CommandInfo>,
    /// Enums whose values can change later, by name.
    pub soft_enums: Vec<(String, Vec<String>)>,
    /// Limits on an enum's value: its index, the enum's, then each constraint, as 0 for cheats on
    /// and 1 for an operator.
    pub constraints: Vec<(u32, u32, Vec<u8>)>,
}

/// The lists of an AvailableCommands packet, read back from its body: every table it holds,
/// and each command left as the bytes it was sent as.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandTables {
    pub enum_values: Vec<String>,
    pub chained_values: Vec<String>,
    pub suffixes: Vec<String>,
    pub enums: Vec<(String, Vec<u32>)>,
    pub chained: Vec<(String, Vec<(u32, u32)>)>,
    /// Each command by name, with its bytes from its name to its last overload.
    pub commands: Vec<(String, Bytes)>,
    pub soft_enums: Vec<(String, Vec<String>)>,
    pub constraints: Vec<(u32, u32, Vec<u8>)>,
}

impl CommandTables {
    /// Reads a body laid out as [`AvailableCommandsPacket`] writes one, every byte of it.
    pub fn read(body: Bytes) -> Result<Self> {
        let mut r = Reader::new(body.clone());
        let text = |r: &mut Reader| -> Result<String> {
            String::from_utf8(r.read_string()?.to_vec()).map_err(|_| Error::Invalid("command text"))
        };
        let texts = |r: &mut Reader| -> Result<Vec<String>> {
            (0..r.read_var_u32()?).map(|_| text(r)).collect()
        };
        let enum_values = texts(&mut r)?;
        let chained_values = texts(&mut r)?;
        let suffixes = texts(&mut r)?;
        let enums = (0..r.read_var_u32()?)
            .map(|_| {
                let name = text(&mut r)?;
                let values = (0..r.read_var_u32()?).map(|_| r.read_u32_le()).collect::<Result<_>>()?;
                Ok((name, values))
            })
            .collect::<Result<_>>()?;
        let chained = (0..r.read_var_u32()?)
            .map(|_| {
                let name = text(&mut r)?;
                let values = (0..r.read_var_u32()?)
                    .map(|_| Ok((r.read_var_u32()?, r.read_var_u32()?)))
                    .collect::<Result<_>>()?;
                Ok((name, values))
            })
            .collect::<Result<_>>()?;
        let mut commands = Vec::new();
        for _ in 0..r.read_var_u32()? {
            let start = body.len() - r.remaining();
            let name = text(&mut r)?;
            r.read_string()?;
            r.read_u16_le()?;
            r.read_string()?;
            r.read_u32_le()?;
            for _ in 0..r.read_var_u32()? {
                r.read_u32_le()?;
            }
            for _ in 0..r.read_var_u32()? {
                r.read_bool()?;
                for _ in 0..r.read_var_u32()? {
                    r.read_string()?;
                    r.read_u32_le()?;
                    r.read_bool()?;
                    r.read_u8()?;
                }
            }
            commands.push((name, body.slice(start..body.len() - r.remaining())));
        }
        let soft_enums =
            (0..r.read_var_u32()?).map(|_| Ok((text(&mut r)?, texts(&mut r)?))).collect::<Result<_>>()?;
        let constraints = (0..r.read_var_u32()?)
            .map(|_| {
                let (value, list) = (r.read_u32_le()?, r.read_u32_le()?);
                let length = r.read_var_u32()? as usize;
                Ok((value, list, r.read_bytes(length)?.to_vec()))
            })
            .collect::<Result<_>>()?;
        if r.remaining() != 0 {
            return Err(Error::TrailingBytes(r.remaining()));
        }
        Ok(Self { enum_values, chained_values, suffixes, enums, chained, commands, soft_enums, constraints })
    }
}

impl Wire for AvailableCommandsPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.enum_values.len() as u32);
        self.enum_values.iter().for_each(|value| w.write_string(value.as_bytes()));
        w.write_var_u32(self.chained_values.len() as u32);
        self.chained_values.iter().for_each(|value| w.write_string(value.as_bytes()));
        w.write_var_u32(self.suffixes.len() as u32);
        self.suffixes.iter().for_each(|suffix| w.write_string(suffix.as_bytes()));
        w.write_var_u32(self.enums.len() as u32);
        // This client (1.26.60) reads every enum value index as a fixed little-endian u32. The
        // gophertunnel-style byte/short/int sizing by enum count makes it reject the packet
        // ("invalid numeric value") and drop the connection, so it is kept fixed here.
        for (name, indices) in &self.enums {
            w.write_string(name.as_bytes());
            w.write_var_u32(indices.len() as u32);
            indices.iter().for_each(|&index| w.write_u32_le(index));
        }
        w.write_var_u32(self.chained.len() as u32);
        for (name, values) in &self.chained {
            w.write_string(name.as_bytes());
            w.write_var_u32(values.len() as u32);
            for &(index, value) in values {
                w.write_var_u32(index);
                w.write_var_u32(value);
            }
        }
        w.write_var_u32(self.commands.len() as u32);
        for command in &self.commands {
            w.write_string(command.name.as_bytes());
            w.write_string(&command.description);
            w.write_u16_le(command.flags);
            w.write_string(command.permission.as_bytes());
            w.write_u32_le(command.aliases_offset);
            w.write_var_u32(command.chained.len() as u32);
            command.chained.iter().for_each(|&offset| w.write_u32_le(offset));
            w.write_var_u32(command.overloads.len() as u32);
            for parameters in &command.overloads {
                w.write_bool(!command.chained.is_empty());
                w.write_var_u32(parameters.len() as u32);
                for parameter in parameters {
                    w.write_string(parameter.name.as_bytes());
                    w.write_u32_le(parameter.kind.wire());
                    w.write_bool(parameter.optional);
                    w.write_u8(parameter.options);
                }
            }
        }
        w.write_var_u32(self.soft_enums.len() as u32);
        for (name, values) in &self.soft_enums {
            w.write_string(name.as_bytes());
            w.write_var_u32(values.len() as u32);
            values.iter().for_each(|value| w.write_string(value.as_bytes()));
        }
        w.write_var_u32(self.constraints.len() as u32);
        for (value, list, constraints) in &self.constraints {
            w.write_u32_le(*value);
            w.write_u32_le(*list);
            w.write_var_u32(constraints.len() as u32);
            w.extend_from_slice(constraints);
        }
    }
}

impl Packet for AvailableCommandsPacket {
    const ID: u32 = 76;
    const NAME: &'static str = "AvailableCommandsPacket";
}

/// Sent by clients every tick.
pub const PLAYER_AUTH_INPUT: u32 = 144;

/// Reads the action and target from an Interact body. The position after them is optional, and
/// nothing needs it yet.
pub fn interact_action(body: Bytes) -> Result<(u8, u64)> {
    let mut reader = Reader::new(body);
    Ok((reader.read_u8()?, reader.read_var_u64()?))
}

/// Values of [`LevelEventPacket`](crate::generated::LevelEventPacket) that breaking uses.
pub mod level_event {
    pub const DESTROY_BLOCK: i32 = 2001;
    /// A block's breaking particles without its sound.
    pub const PARTICLES_DESTROY_BLOCK_NO_SOUND: i32 = 2021;
    pub const START_BLOCK_CRACKING: i32 = 3600;
    pub const STOP_BLOCK_CRACKING: i32 = 3601;
    pub const UPDATE_BLOCK_CRACKING: i32 = 3602;
    /// The first of six, one for each block face in order.
    pub const CRACK_PARTICLES_DOWN: i32 = 3603;
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LevelSoundEventPacket {
    pub sound: &'static str,
    pub position: [f32; 3],
    pub data: i32,
    /// The type of the entity making it, empty for none, as BDS sends a block's sound.
    pub actor: &'static str,
    /// Its unique id, -1 for none.
    pub unique_id: i64,
}

impl LevelSoundEventPacket {
    /// A sound no entity makes.
    pub fn plain(sound: &'static str, position: [f32; 3], data: i32) -> Self {
        Self { sound, position, data, actor: "", unique_id: -1 }
    }
}

impl Wire for LevelSoundEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(self.sound.as_bytes());
        self.position.iter().for_each(|&v| w.write_f32(v));
        w.write_var_i32(self.data);
        w.write_string(self.actor.as_bytes());
        w.write_bool(false); // baby mob
        w.write_bool(false); // disable relative volume
        w.write_i64_le(self.unique_id);
        w.write_bool(false); // fire at position is absent
    }
}

impl Packet for LevelSoundEventPacket {
    const ID: u32 = 123;
    const NAME: &'static str = "LevelSoundEventPacket";
}

/// EventPacket's RaidUpdate (type 19, ordinal 14): a raid's wave, its wave count and whether
/// it was won, sent by the player's unique id.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RaidUpdateEventPacket {
    pub unique_id: i64,
    pub wave: i32,
    pub waves: i32,
    pub won: bool,
}

impl Wire for RaidUpdateEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_i32(19);
        w.write_bool(true);
        w.write_var_u32(14);
        w.write_var_i32(self.wave);
        w.write_var_i32(self.waves);
        w.write_bool(self.won);
    }
}

impl Packet for RaidUpdateEventPacket {
    const ID: u32 = 65;
    const NAME: &'static str = "EventPacket";
}

/// EventPacket's SlashCommandExecuted (type 11, ordinal 8): a command a player ran, by its
/// name, how many it went right for, and its failures' messages joined with `;`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CommandEventPacket {
    pub unique_id: i64,
    pub success_count: i32,
    pub failures: Vec<String>,
    pub command: String,
}

impl Wire for CommandEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_i32(11);
        w.write_bool(true);
        w.write_var_u32(8);
        w.write_var_i32(self.success_count);
        w.write_var_i32(self.failures.len() as i32);
        w.write_string(self.command.as_bytes());
        w.write_string(self.failures.join(";").as_bytes());
    }
}

impl Packet for CommandEventPacket {
    const ID: u32 = 65;
    const NAME: &'static str = "EventPacket";
}

/// EventPacket's ActorDefinition (type 18, ordinal 13): an event of the player's own entity
/// definition that ran, by name, as BDS sent `minecraft:trigger_raid` (probe e1).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DefinitionEventPacket {
    pub unique_id: i64,
    pub event: String,
}

impl Wire for DefinitionEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_i32(18);
        w.write_bool(true);
        w.write_var_u32(13);
        w.write_string(self.event.as_bytes());
    }
}

impl Packet for DefinitionEventPacket {
    const ID: u32 = 65;
    const NAME: &'static str = "EventPacket";
}

/// EventPacket's PlayerDied (type 6, ordinal 6): what killed the player, its variant, the
/// damage cause and whether it was in a raid.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeathEventPacket {
    pub unique_id: i64,
    pub attacker: i32,
    pub attacker_variant: i32,
    pub cause: i32,
    pub in_raid: bool,
}

impl Wire for DeathEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_i32(6);
        w.write_bool(true);
        w.write_var_u32(6);
        w.write_var_i32(self.attacker);
        w.write_var_i32(self.attacker_variant);
        w.write_var_i32(self.cause);
        w.write_bool(self.in_raid);
    }
}

impl Packet for DeathEventPacket {
    const ID: u32 = 65;
    const NAME: &'static str = "EventPacket";
}

/// EventPacket's EntityInteract (type 1, ordinal 1): the mob a player used, how, and its type
/// number, variant and colour.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InteractEventPacket {
    pub unique_id: i64,
    pub target: i64,
    pub interaction: u8,
    pub entity_type: i32,
    pub variant: i32,
    pub colour: u8,
}

impl Wire for InteractEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_i32(1);
        w.write_bool(true);
        w.write_var_u32(1);
        w.write_var_i64(self.target);
        w.write_u8(self.interaction);
        w.write_var_i32(self.entity_type);
        w.write_var_i32(self.variant);
        w.write_u8(self.colour);
    }
}

impl Packet for InteractEventPacket {
    const ID: u32 = 65;
    const NAME: &'static str = "EventPacket";
}

/// EventPacket's MobBorn (type 13, ordinal 9): the baby's type number, variant and colour.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BornEventPacket {
    pub unique_id: i64,
    pub entity_type: i32,
    pub variant: i32,
    pub colour: u8,
}

impl Wire for BornEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_i32(13);
        w.write_bool(true);
        w.write_var_u32(9);
        w.write_var_i32(self.entity_type);
        w.write_var_i32(self.variant);
        w.write_u8(self.colour);
    }
}

impl Packet for BornEventPacket {
    const ID: u32 = 65;
    const NAME: &'static str = "EventPacket";
}

/// EventPacket's PortalBuilt (type 2, ordinal 2) with the dimension it was lit in, and
/// PortalUsed (type 3, ordinal 3) with the dimensions it went from and to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PortalEventPacket {
    pub unique_id: i64,
    pub from: i32,
    pub to: Option<i32>,
}

impl Wire for PortalEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        let kind = if self.to.is_some() { 3 } else { 2 };
        w.write_var_i64(self.unique_id);
        w.write_var_i32(kind);
        w.write_bool(true);
        w.write_var_u32(kind as u32);
        w.write_var_i32(self.from);
        if let Some(to) = self.to {
            w.write_var_i32(to);
        }
    }
}

impl Packet for PortalEventPacket {
    const ID: u32 = 65;
    const NAME: &'static str = "EventPacket";
}

/// EventPacket's PiglinBarter (type 24, ordinal 16): the item a piglin took to barter, by its
/// network id, and whether it was after the player who gave it (probe xs/pg: gold ingot 308).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BarterEventPacket {
    pub unique_id: i64,
    pub item: i32,
    pub targeting: bool,
}

impl Wire for BarterEventPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_i32(24);
        w.write_bool(true);
        w.write_var_u32(16);
        w.write_var_i32(self.item);
        w.write_bool(self.targeting);
    }
}

impl Packet for BarterEventPacket {
    const ID: u32 = 65;
    const NAME: &'static str = "EventPacket";
}

/// A marker on a map: its type, rotation, place in map bytes, label and colour.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapDecoration {
    pub kind: u8,
    pub rotation: u8,
    pub x: u8,
    pub y: u8,
    pub label: String,
    /// ARGB.
    pub colour: u32,
}

/// What a map shows, as BDS's MapItemSavedData sends it: the maps it is part of on creation,
/// its markers and the entities they follow, and a rectangle of pixels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClientboundMapItemDataPacket {
    pub map_id: i64,
    pub dimension: u8,
    pub locked: bool,
    pub origin: [i32; 3],
    pub included_in: Option<Vec<i64>>,
    pub scale: Option<u8>,
    /// The markers, each with the unique id of the entity it follows.
    pub decorations: Option<Vec<(i64, MapDecoration)>>,
    /// Width, height, x and y offsets, and each pixel as ARGB.
    pub pixels: Option<(i32, i32, i32, i32, Vec<u32>)>,
}

impl Wire for ClientboundMapItemDataPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        const TRACKED_ENTITY: i32 = 0;
        w.write_var_i64(self.map_id);
        w.write_u8(self.dimension);
        w.write_bool(self.locked);
        self.origin.iter().for_each(|&v| w.write_var_i32(v));
        w.write_bool(self.included_in.is_some());
        if let Some(ids) = &self.included_in {
            w.write_var_u32(ids.len() as u32);
            ids.iter().for_each(|&id| w.write_var_i64(id));
        }
        w.write_bool(self.scale.is_some());
        if let Some(scale) = self.scale {
            w.write_u8(scale);
        }
        let decorations = self.decorations.as_deref();
        for part in 0..2 {
            w.write_bool(decorations.is_some());
            let Some(decorations) = decorations else { continue };
            w.write_var_u32(decorations.len() as u32);
            for (entity, d) in decorations {
                if part == 0 {
                    w.write_i32_le(TRACKED_ENTITY);
                    w.write_bool(true);
                    w.write_var_i64(*entity);
                    w.write_bool(false);
                } else {
                    [d.kind, d.rotation, d.x, d.y].iter().for_each(|&v| w.write_u8(v));
                    w.write_string(d.label.as_bytes());
                    w.write_u32_le(d.colour);
                }
            }
        }
        let (width, height, x, y, pixels) = match &self.pixels {
            Some((width, height, x, y, pixels)) => (*width, *height, *x, *y, Some(pixels)),
            None => (0, 0, 0, 0, None),
        };
        for v in [width, height, x, y] {
            w.write_bool(pixels.is_some());
            if pixels.is_some() {
                w.write_var_i32(v);
            }
        }
        w.write_bool(pixels.is_some());
        if let Some(pixels) = pixels {
            w.write_var_u32(pixels.len() as u32);
            pixels.iter().for_each(|&p| w.write_u32_le(p));
        }
    }
}

impl Packet for ClientboundMapItemDataPacket {
    const ID: u32 = 67;
    const NAME: &'static str = "ClientboundMapItemDataPacket";
}

/// A sound a client asks to play, which the server passes on to everyone near, the client too: it
/// doesn't play swimming, splashing and the like for itself.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClientSoundPacket {
    pub sound: Bytes,
    pub position: [f32; 3],
    pub data: i32,
    pub actor_type: Bytes,
    pub baby: bool,
    pub disable_relative_volume: bool,
    pub unique_id: i64,
    /// Where the sound plays, in place of the entity's position.
    pub fire_at: Option<[f32; 3]>,
}

impl Wire for ClientSoundPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let sound = r.read_string()?;
        let position = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
        Ok(Self {
            sound,
            position,
            data: r.read_var_i32()?,
            actor_type: r.read_string()?,
            baby: r.read_bool()?,
            disable_relative_volume: r.read_bool()?,
            unique_id: r.read_i64_le()?,
            fire_at: match r.read_bool()? {
                true => Some([r.read_f32()?, r.read_f32()?, r.read_f32()?]),
                false => None,
            },
        })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(&self.sound);
        self.position.iter().for_each(|&v| w.write_f32(v));
        w.write_var_i32(self.data);
        w.write_string(&self.actor_type);
        w.write_bool(self.baby);
        w.write_bool(self.disable_relative_volume);
        w.write_i64_le(self.unique_id);
        w.write_bool(self.fire_at.is_some());
        self.fire_at.iter().flatten().for_each(|&v| w.write_f32(v));
    }
}

impl Packet for ClientSoundPacket {
    const ID: u32 = 123;
    const NAME: &'static str = "LevelSoundEventPacket";
}

/// The server's half of the encryption handshake: an ES384 JWT naming its key and a salt. The
/// generated schema can't follow its payload, so it's written out here as Helix's protocol has it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServerToClientHandshakePacket {
    pub token: Bytes,
}

impl Wire for ServerToClientHandshakePacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Self { token: r.read_string()? })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(&self.token);
    }
}

impl Packet for ServerToClientHandshakePacket {
    const ID: u32 = 3;
    const NAME: &'static str = "ServerToClientHandshakePacket";
}

/// A book and quill edited or signed in an inventory slot. The generated schema can't read its
/// union, so it's written out here as Helix's protocol has it.
#[derive(Debug, Clone, PartialEq)]
pub struct BookEditPacket {
    pub slot: i32,
    pub action: BookAction,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BookAction {
    ReplacePage { page: i32, text: Bytes, photo: Bytes },
    AddPage { page: i32, text: Bytes, photo: Bytes },
    DeletePage { page: i32 },
    SwapPages { page: i32, other: i32 },
    Sign { title: Bytes, author: Bytes, xuid: Bytes },
}

impl Wire for BookEditPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let slot = r.read_var_i32()?;
        let action = match r.read_var_u32()? {
            0 => BookAction::ReplacePage {
                page: r.read_var_i32()?,
                text: r.read_string()?,
                photo: r.read_string()?,
            },
            1 => BookAction::AddPage {
                page: r.read_var_i32()?,
                text: r.read_string()?,
                photo: r.read_string()?,
            },
            2 => BookAction::DeletePage { page: r.read_var_i32()? },
            3 => BookAction::SwapPages { page: r.read_var_i32()?, other: r.read_var_i32()? },
            4 => BookAction::Sign {
                title: r.read_string()?,
                author: r.read_string()?,
                xuid: r.read_string()?,
            },
            _ => return Err(Error::Invalid("book edit action")),
        };
        Ok(Self { slot, action })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i32(self.slot);
        match &self.action {
            BookAction::ReplacePage { page, text, photo }
            | BookAction::AddPage { page, text, photo } => {
                let add = matches!(self.action, BookAction::AddPage { .. });
                w.write_var_u32(u32::from(add));
                w.write_var_i32(*page);
                w.write_string(text);
                w.write_string(photo);
            }
            BookAction::DeletePage { page } => {
                w.write_var_u32(2);
                w.write_var_i32(*page);
            }
            BookAction::SwapPages { page, other } => {
                w.write_var_u32(3);
                w.write_var_i32(*page);
                w.write_var_i32(*other);
            }
            BookAction::Sign { title, author, xuid } => {
                w.write_var_u32(4);
                w.write_string(title);
                w.write_string(author);
                w.write_string(xuid);
            }
        }
    }
}

impl Packet for BookEditPacket {
    const ID: u32 = 97;
    const NAME: &'static str = "BookEditPacket";
}

/// Bits of an actor's flags, sent under its first data key.
pub mod actor_flag {
    pub const ON_FIRE: i64 = 1;
    pub const SNEAKING: i64 = 1 << 1;
    pub const USING_ITEM: i64 = 1 << 4;
    pub const INVISIBLE: i64 = 1 << 5;
    pub const CRITICAL: i64 = 1 << 13;
    pub const SHOW_NAME: i64 = 1 << 14;
    pub const ALWAYS_SHOW_NAME: i64 = 1 << 15;
    pub const NO_AI: i64 = 1 << 16;
    pub const SILENT: i64 = 1 << 17;
    /// An End crystal's base shows (Helix protocol entity_metadata.go).
    pub const SHOW_BOTTOM: i64 = 1 << 38;
    /// In the second set, flags 64 and up.
    pub const BLOCKING: i64 = 1 << (72 - 64);
    pub const TRANSITION_BLOCKING: i64 = 1 << (73 - 64);
    pub const BLOCKED_USING_SHIELD: i64 = 1 << (74 - 64);
    pub const BLOCKED_USING_DAMAGED_SHIELD: i64 = 1 << (75 - 64);
    /// The second set a player has whatever it does, as Helix read it from BDS.
    pub const PLAYER_TWO: i64 = 35_184_405_643_264;
    pub const SPRINTING: i64 = 1 << 3;
    pub const CAN_CLIMB: i64 = 1 << 19;
    pub const GLIDING: i64 = 1 << 32;
    pub const BREATHING: i64 = 1 << 35;
    pub const HAS_COLLISION: i64 = 1 << 48;
    pub const HAS_GRAVITY: i64 = 1 << 49;
    /// A Riptide spin attack is running.
    pub const DAMAGE_NEARBY_MOBS: i64 = 1 << 56;
    pub const SWIMMING: i64 = 1 << 57;
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActorValue {
    Byte(u8),
    Short(i16),
    Int(i32),
    Float(f32),
    Text(Bytes),
    /// An empty compound tag.
    Blank,
    Position([i32; 3]),
    Long(i64),
    Size([f32; 3]),
    /// A compound tag, as a firework's item.
    Tag(crate::nbt::Tag),
}

impl ActorValue {
    pub fn encode(&self, key: u32, w: &mut BytesMut) {
        let kind = match self {
            Self::Byte(_) => 0,
            Self::Short(_) => 1,
            Self::Int(_) => 2,
            Self::Float(_) => 3,
            Self::Text(_) => 4,
            Self::Blank => 5,
            Self::Position(_) => 6,
            Self::Long(_) => 7,
            Self::Size(_) => 8,
            Self::Tag(_) => 5,
        };
        w.write_var_u32(key);
        w.write_var_u32(kind);
        w.write_u8(kind as u8); // the same type again, for older readers
        match self {
            Self::Byte(value) => w.write_u8(*value),
            Self::Short(value) => w.write_i16_le(*value),
            Self::Int(value) => w.write_var_i32(*value),
            Self::Float(value) => w.write_f32(*value),
            Self::Text(value) => w.write_string(value),
            Self::Blank => Nbt::EMPTY.encode(w),
            Self::Position(value) => value.iter().for_each(|&v| w.write_var_i32(v)),
            Self::Long(value) => w.write_var_i64(*value),
            Self::Size(value) => value.iter().for_each(|&v| w.write_f32(v)),
            Self::Tag(tag) => tag.write_network(b"", w),
        }
    }
}

/// Writes an actor's data list, in the key order some entries depend on.
pub fn write_actor_data(w: &mut BytesMut, entries: &[(u32, ActorValue)]) {
    let mut entries: Vec<_> = entries.iter().collect();
    entries.sort_by_key(|(key, _)| *key);
    w.write_var_u32(entries.len() as u32);
    entries.iter().for_each(|(key, value)| value.encode(*key, w));
}

/// The actor data an actor is added with. BDS 1.26.70 sends key 142 with every actor, a zero
/// byte where nothing set it.
pub fn write_spawn_data(w: &mut BytesMut, entries: &[(u32, ActorValue)]) {
    const ALWAYS_SENT: u32 = 142;
    if entries.iter().any(|(key, _)| *key == ALWAYS_SENT) {
        return write_actor_data(w, entries);
    }
    let mut entries = entries.to_vec();
    entries.push((ALWAYS_SENT, ActorValue::Byte(0)));
    write_actor_data(w, &entries);
}

/// An actor's `client_sync` property values, as PropertySyncData carries them: ints, bools
/// and enums by their index in the entity's synced list, floats apart.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActorProperties {
    pub ints: Vec<(u32, i32)>,
    pub floats: Vec<(u32, f32)>,
}

impl ActorProperties {
    pub fn write(&self, w: &mut BytesMut) {
        w.write_var_u32(self.ints.len() as u32);
        for &(index, value) in &self.ints {
            w.write_var_u32(index);
            w.write_var_i32(value);
        }
        w.write_var_u32(self.floats.len() as u32);
        for &(index, value) in &self.floats {
            w.write_var_u32(index);
            w.write_f32(value);
        }
    }
}

/// SetActorData with property values, as BDS sends a mob's changed properties alone and a
/// summoned mob's again with its data.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SetActorPropertiesPacket {
    pub runtime_id: u64,
    pub entries: Vec<(u32, ActorValue)>,
    pub properties: ActorProperties,
    pub tick: u64,
}

impl Wire for SetActorPropertiesPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u64(self.runtime_id);
        write_actor_data(w, &self.entries);
        self.properties.write(w);
        w.write_var_u64(self.tick);
    }
}

impl Packet for SetActorPropertiesPacket {
    const ID: u32 = 39;
    const NAME: &'static str = "SetActorDataPacket";
}

/// An actor's data. Entries go out in key order, which some of them depend on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SetActorDataPacket {
    pub runtime_id: u64,
    pub entries: Vec<(u32, ActorValue)>,
    pub tick: u64,
}

impl Wire for SetActorDataPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u64(self.runtime_id);
        write_actor_data(w, &self.entries);
        w.write_var_u32(0); // integer properties
        w.write_var_u32(0); // float properties
        w.write_var_u64(self.tick);
    }
}

impl Packet for SetActorDataPacket {
    const ID: u32 = 39;
    const NAME: &'static str = "SetActorDataPacket";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockAction {
    pub action: i32,
    pub position: [i32; 3],
    pub face: i32,
}

/// The parts of a PlayerAuthInput the server uses.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AuthInput {
    pub position: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub stack_request: Option<StackRequest>,
    /// Values of `player_auth_input_data` the client set this tick.
    pub flags: Vec<i32>,
    pub tick: u64,
    pub block_actions: Vec<BlockAction>,
    /// The `input_mode` the client last used: mouse, touch, gamepad or motion controller.
    pub input_mode: u32,
    /// The movement the client's controls ask for, x sideways and z forwards, each -1 to 1.
    pub move_vector: [f32; 2],
    /// How far the client moved the player this tick, in blocks: its velocity.
    pub delta: [f32; 3],
    /// The vehicle the client moves itself, by unique id, and the pitch and yaw it gave it.
    pub predicted_vehicle: Option<i64>,
    pub vehicle_rotation: Option<[f32; 2]>,
    /// An item used on a block, which clients send here rather than as an InventoryTransaction.
    pub item_use: Option<UseItemOn>,
    /// The pitch and yaw the client aims its interactions along.
    pub interact_rotation: Option<[f32; 2]>,
    /// The way the client's camera faces, when it sent it.
    pub camera: Option<[f32; 3]>,
}

impl AuthInput {
    pub fn has(&self, flag: i32) -> bool {
        self.flags.contains(&flag)
    }
}

/// Reads a PlayerAuthInput body. Only the position is required, so a tick that can't be read past
/// it still moves the player, but one that fails BDS's validation is refused whole.
pub fn auth_input(body: Bytes) -> Result<AuthInput> {
    let mut reader = Reader::new(body);
    let pitch = reader.read_f32()?;
    let yaw = reader.read_f32()?;
    let position = [reader.read_f32()?, reader.read_f32()?, reader.read_f32()?];
    let mut input = AuthInput { position, yaw, pitch, ..Default::default() };
    if let Err(error @ Error::Invalid(_)) = read_input_details(&mut reader, &mut input) {
        return Err(error);
    }
    input.validate()?;
    Ok(input)
}

/// A rotation or vector BDS takes: every part finite.
fn finite(values: &[f32]) -> bool {
    values.iter().all(|value| value.is_finite())
}

/// A finite value read for its check alone.
fn read_finite(r: &mut Reader, what: &'static str) -> Result<()> {
    if r.read_f32()?.is_finite() { Ok(()) } else { Err(Error::Invalid(what)) }
}

impl AuthInput {
    /// PlayerAuthInputPacketPayload's validation (0x8408320): rotations and vectors finite, and
    /// the position under 2^25 on each axis (0xC07F340). NaN or infinity here, passed on to
    /// other players, crashes their clients.
    fn validate(&self) -> Result<()> {
        const MOST_POSITION: f32 = 33_554_432.0;
        if !self.position.iter().all(|value| value.abs() < MOST_POSITION) {
            return Err(Error::Invalid("input position"));
        }
        let vectors = [
            &[self.pitch, self.yaw][..],
            &self.move_vector,
            &self.delta,
            self.interact_rotation.as_ref().map_or(&[][..], |rotation| &rotation[..]),
            self.vehicle_rotation.as_ref().map_or(&[][..], |rotation| &rotation[..]),
            self.camera.as_ref().map_or(&[][..], |camera| &camera[..]),
            self.item_use.as_ref().map_or(&[][..], |used| &used.clicked[..]),
        ];
        if vectors.iter().all(|vector| finite(vector)) {
            Ok(())
        } else {
            Err(Error::Invalid("input rotation or vector"))
        }
    }
}

fn read_input_details(r: &mut Reader, input: &mut AuthInput) -> Result<()> {
    input.move_vector = [r.read_f32()?, r.read_f32()?];
    read_finite(r, "input head yaw")?;
    for _ in 0..r.read_var_u32()? {
        input.flags.push(r.read_var_i32()?);
    }
    input.input_mode = r.read_var_u32()?;
    r.read_var_u32()?; // play mode
    r.read_var_i32()?; // interaction model
    input.interact_rotation = Some([r.read_f32()?, r.read_f32()?]);
    input.tick = r.read_var_u64()?;
    input.delta = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
    let delta_y = input.delta[1];
    // A collision moving up is a ceiling, as when swimming up under one.
    input.on_ground = input.has(player_auth_input_data::VERTICAL_COLLISION) && delta_y <= 0.0;

    if r.read_bool()? {
        input.item_use = item_interaction(r)?;
    }
    if r.read_bool()? {
        let request = StackRequest::read(r)?;
        let unknown = request.unknown;
        input.stack_request = Some(request);
        if unknown {
            return Ok(());
        }
    }
    if r.read_bool()? {
        for _ in 0..r.read_var_u32()? {
            let action = r.read_var_i32()?;
            let position = BlockPos::decode(r)?;
            let face = r.read_var_i32()?;
            let position = [position.x, position.y, position.z];
            input.block_actions.push(BlockAction { action, position, face });
        }
    }
    if r.read_bool()? {
        input.vehicle_rotation = Some([r.read_f32()?, r.read_f32()?]);
    }
    if r.read_bool()? {
        input.predicted_vehicle = Some(r.read_var_i64()?);
    }
    read_finite(r, "input analogue move vector")?;
    read_finite(r, "input analogue move vector")?;
    input.camera = Some([r.read_f32()?, r.read_f32()?, r.read_f32()?]);
    Ok(())
}

/// The client sends this with text a player typed into an anvil, sign or book for the server to
/// moderate, and won't act on the text until the server answers with the same packet and
/// `from_server` set. Basalt approves the text unchanged, so a renamed anvil item can be taken
/// while the player is still typing the name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FilterTextPacket {
    pub text: Bytes,
    /// False on the client's question, true on the server's answer.
    pub from_server: bool,
}

impl Wire for FilterTextPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Self { text: r.read_string()?, from_server: r.read_bool()? })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(&self.text);
        w.write_bool(self.from_server);
    }
}

impl Packet for FilterTextPacket {
    const ID: u32 = 163;
    const NAME: &'static str = "FilterTextPacket";
}

/// The structure block editor's state, sent when a player changes a setting or hits save or load.
/// Matches gophertunnel's `packet.StructureBlockUpdate`; the schema can't place [`StructureSettings`]
/// inline, so it's written by hand. The position is a `UBlockPos` as gophertunnel reads it, with an
/// unsigned y, so a structure block below y 0 round-trips.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StructureBlockUpdatePacket {
    pub position: BlockPos,
    pub structure_name: Bytes,
    /// The name after the client's text filter, when it sent one.
    pub filtered_structure_name: Option<Bytes>,
    pub data_field: Bytes,
    pub include_players: bool,
    pub show_bounding_box: bool,
    /// One of [`structure_block_type`](crate::generated::enums::structure_block_type).
    pub structure_block_type: i32,
    pub settings: StructureSettings,
    /// One of [`structure_redstone_save_mode`](crate::generated::enums::structure_redstone_save_mode).
    pub redstone_save_mode: u8,
    pub should_trigger: bool,
    pub waterlogged: bool,
    pub keep_structure_void: bool,
}

impl Wire for StructureBlockUpdatePacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Self {
            position: BlockPos::decode(r)?,
            structure_name: r.read_string()?,
            filtered_structure_name: if r.read_bool()? { Some(r.read_string()?) } else { None },
            data_field: r.read_string()?,
            include_players: r.read_bool()?,
            show_bounding_box: r.read_bool()?,
            structure_block_type: r.read_var_i32()?,
            settings: StructureSettings::decode(r)?,
            redstone_save_mode: r.read_u8()?,
            should_trigger: r.read_bool()?,
            waterlogged: r.read_bool()?,
            keep_structure_void: r.read_bool()?,
        })
    }

    fn encode(&self, w: &mut BytesMut) {
        self.position.encode(w);
        w.write_string(&self.structure_name);
        w.write_bool(self.filtered_structure_name.is_some());
        if let Some(name) = &self.filtered_structure_name {
            w.write_string(name);
        }
        w.write_string(&self.data_field);
        w.write_bool(self.include_players);
        w.write_bool(self.show_bounding_box);
        w.write_var_i32(self.structure_block_type);
        self.settings.encode(w);
        w.write_u8(self.redstone_save_mode);
        w.write_bool(self.should_trigger);
        w.write_bool(self.waterlogged);
        w.write_bool(self.keep_structure_void);
    }
}

impl Packet for StructureBlockUpdatePacket {
    const ID: u32 = 90;
    const NAME: &'static str = "StructureBlockUpdatePacket";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structure_block_update_round_trips_with_a_negative_y() {
        use crate::generated::enums::structure_block_type;
        let packet = StructureBlockUpdatePacket {
            position: BlockPos { x: 4, y: -59, z: -8 },
            structure_name: Bytes::from_static(b"mystructure:vault"),
            filtered_structure_name: Some(Bytes::from_static(b"mystructure:vault")),
            data_field: Bytes::new(),
            include_players: true,
            show_bounding_box: true,
            structure_block_type: structure_block_type::SAVE,
            settings: StructureSettings {
                structure_size: BlockPos { x: 3, y: 2, z: 5 },
                structure_offset: BlockPos { x: 0, y: -1, z: 0 },
                integrity_value: 100.0,
                rotation: 1,
                mirror: 2,
                ..StructureSettings::default()
            },
            redstone_save_mode: 1,
            should_trigger: true,
            waterlogged: false,
            keep_structure_void: true,
        };
        let mut encoded = BytesMut::new();
        packet.encode(&mut encoded);
        let read = StructureBlockUpdatePacket::decode(&mut Reader::new(encoded.freeze())).unwrap();
        assert_eq!(read, packet);
        assert_eq!(read.position.y, -59, "the signed y comes back negative");
    }

    #[test]
    fn a_barter_event_is_its_type_ordinal_item_and_flag() {
        let packet = BarterEventPacket { unique_id: -3, item: 308, targeting: false };
        let mut encoded = BytesMut::new();
        packet.encode(&mut encoded);
        // -3 and 308 zigzagged, type 24 (48), present, ordinal 16, then the flag.
        assert_eq!(encoded.as_ref(), [5, 48, 1, 16, 0xE8, 0x04, 0]);
    }

    #[test]
    fn filter_text_round_trips_text_then_flag() {
        let packet = FilterTextPacket { text: Bytes::from_static(b"Excalibur"), from_server: true };
        let mut encoded = BytesMut::new();
        packet.encode(&mut encoded);
        // The string's length byte, its bytes, then the from_server flag.
        assert_eq!(encoded.as_ref(), [&[9][..], b"Excalibur", &[1]].concat());
        assert_eq!(FilterTextPacket::decode(&mut Reader::new(encoded.freeze())).unwrap(), packet);
    }

    fn input_body(block_action: bool, item_action: Option<i32>) -> Bytes {
        let mut w = BytesMut::new();
        [0.0, 0.0, 1.0, 70.0, 2.0].iter().for_each(|&v| w.write_f32(v));
        w.extend_from_slice(&[0; 12]);
        w.write_var_u32(1);
        w.write_var_i32(player_auth_input_data::VERTICAL_COLLISION);
        w.write_var_u32(0);
        w.write_var_u32(0);
        w.write_var_i32(0);
        w.extend_from_slice(&[0; 8]);
        w.write_var_u64(7);
        w.write_f32(0.0);
        w.write_f32(-0.1);
        w.write_f32(0.0);
        w.write_bool(item_action.is_some());
        if let Some(action) = item_action {
            w.write_var_i32(0);
            w.write_bool(false);
            w.write_var_u32(0);
            w.write_var_i32(action);
            w.write_u8(0);
            BlockPos { x: 5, y: -60, z: 2 }.encode(&mut w);
            w.write_u8(1);
            w.write_var_i32(0);
            w.write_u8(0);
            w.extend_from_slice(&[0; 4]);
            w.write_var_u32(0);
            w.write_bool(true);
            w.write_var_i32(5);
            w.write_var_u32(0);
            w.write_string(&[1, 2, 3]);
            w.extend_from_slice(&[0; 24]);
            w.write_var_u32(0);
            w.write_u8(0);
            w.write_u8(0);
        }
        w.write_bool(false);
        w.write_bool(block_action);
        if block_action {
            w.write_var_u32(1);
            w.write_var_i32(0);
            BlockPos { x: 3, y: -60, z: -4 }.encode(&mut w);
            w.write_var_i32(1);
        }
        w.freeze()
    }

    #[test]
    fn auth_input_reads_block_actions() {
        let input = auth_input(input_body(true, None)).unwrap();
        assert_eq!(input.position, [1.0, 70.0, 2.0]);
        assert!(input.on_ground);
        let action = BlockAction { action: 0, position: [3, -60, -4], face: 1 };
        assert_eq!(input.block_actions, [action]);
    }

    #[test]
    fn actor_data_is_sorted_with_the_type_written_twice() {
        let entries = vec![(7, ActorValue::Short(300)), (0, ActorValue::Long(1))];
        let packet = SetActorDataPacket { runtime_id: 1, entries, tick: 5 };
        let mut encoded = BytesMut::new();
        packet.encode(&mut encoded);
        assert_eq!(encoded[..], [1, 2, 0, 7, 7, 2, 7, 1, 1, 0x2c, 1, 0, 0, 5]);
    }

    #[test]
    fn a_command_keeps_its_origin_for_the_answer() {
        let mut origin = BytesMut::new();
        origin.write_string(b"player");
        origin.extend_from_slice(&[7; 16]);
        origin.write_string(b"id");
        origin.write_i64_le(-1);
        let mut body = BytesMut::new();
        body.write_string(b"/gm c");
        body.extend_from_slice(&origin);
        body.write_bool(false);
        body.write_string(b"52");

        let request = command_request(body.freeze()).unwrap();
        assert_eq!(request.line, "/gm c");
        assert_eq!(request.origin, origin);
    }

    #[test]
    fn a_pack_response_carries_the_packs_to_send() {
        let packet = ResourcePackClientResponsePacket {
            response: pack_response::DOWNLOADING,
            packs: vec![Bytes::from_static(b"id_1.0.0")],
        };
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        assert_eq!(w[..], *b"\x01\x0bdownloading\x01\x08id_1.0.0");
        let decoded = ResourcePackClientResponsePacket::decode(&mut Reader::new(w.freeze()));
        assert_eq!(decoded.unwrap(), packet);
    }

    #[test]
    fn commands_list_in_the_order_the_client_reads() {
        let packet = AvailableCommandsPacket {
            enum_values: vec!["a".to_string()],
            suffixes: Vec::new(),
            enums: vec![("E".to_string(), vec![0])],
            commands: Vec::new(),
            soft_enums: Vec::new(),
            ..AvailableCommandsPacket::default()
        };
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        // Each enum value index is a fixed little-endian u32, as this client reads them.
        assert_eq!(w[..], [1, 1, b'a', 0, 0, 1, 1, b'E', 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn soft_enums_go_last_with_their_values() {
        let packet = AvailableCommandsPacket {
            soft_enums: vec![("S".to_string(), vec!["x".to_string()])],
            ..AvailableCommandsPacket::default()
        };
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        assert_eq!(w[..], [0, 0, 0, 0, 0, 0, 1, 1, b'S', 1, 1, b'x', 0]);
        assert_eq!(ParameterKind::SoftEnum(2).wire(), 0x410_0002);
        assert_eq!(ParameterKind::Command.wire(), 0x10_005A, "BDS sends a whole command as 90");
        assert_eq!(ParameterKind::Message.wire(), 0x10_0044);
        assert_eq!(ParameterKind::Chained(0).wire(), 135_266_304, "as BDS sends /execute's");
    }

    #[test]
    fn constraints_end_the_list_and_read_back() {
        let packet = AvailableCommandsPacket {
            enum_values: vec!["a".to_string()],
            enums: vec![("E".to_string(), vec![0])],
            constraints: vec![(0, 0, vec![0, 1])],
            ..AvailableCommandsPacket::default()
        };
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        // One constraint: the value's and the enum's indices as u32s, then its byte list.
        assert_eq!(w[w.len() - 12..], [1, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 1]);
        let tables = CommandTables::read(w.freeze()).unwrap();
        assert_eq!(tables.enums, packet.enums);
        assert_eq!(tables.constraints, packet.constraints);
    }

    #[test]
    fn auth_input_reads_the_flight_toggles() {
        let mut w = BytesMut::new();
        [0.0, 0.0, 1.0, 70.0, 2.0].iter().for_each(|&v| w.write_f32(v));
        w.extend_from_slice(&[0; 12]);
        w.write_var_u32(1);
        w.write_var_i32(player_auth_input_data::START_FLYING);
        assert!(auth_input(w.freeze()).unwrap().has(player_auth_input_data::START_FLYING));
    }

    #[test]
    fn auth_input_reads_past_an_item_interaction() {
        let input = auth_input(input_body(true, Some(2))).unwrap();
        assert_eq!(input.block_actions.len(), 1);
        assert_eq!(input.item_use, None, "a destroy isn't a use on a block");
    }

    #[test]
    fn auth_input_reads_an_item_used_on_a_block() {
        let input = auth_input(input_body(true, Some(0))).unwrap();
        let used = input.item_use.expect("a click on a block");
        assert_eq!((used.position, used.face, used.repeated), ([5, -60, 2], 1, false));
        assert_eq!(input.block_actions.len(), 1, "read on past it");
    }

    /// PocketMine-MP's GHSA-fm35-jgg3-3grx: NaN or infinity in a move, passed on, crashes other
    /// players' clients. BDS's validation refuses the input whole, as Basalt does now.
    #[test]
    fn an_input_bds_would_not_validate_is_refused() {
        let start = |values: [f32; 5]| {
            let mut w = BytesMut::new();
            values.iter().for_each(|&v| w.write_f32(v));
            w
        };
        for bad in [
            [f32::NAN, 0.0, 1.0, 70.0, 2.0],
            [0.0, f32::INFINITY, 1.0, 70.0, 2.0],
            [0.0, 0.0, f32::NAN, 70.0, 2.0],
            [0.0, 0.0, 1.0, f32::NEG_INFINITY, 2.0],
            [0.0, 0.0, 1.0, 70.0, 33_554_432.0],
        ] {
            assert!(auth_input(start(bad).freeze()).is_err(), "{bad:?}");
        }
        let mut w = start([0.0, 0.0, 1.0, 70.0, 2.0]);
        w.write_f32(f32::NAN); // move vector
        w.extend_from_slice(&[0; 8]);
        assert!(auth_input(w.freeze()).is_err(), "a NaN in the details");
        assert!(auth_input(start([0.0, 0.0, 30_000_000.0, 70.0, 2.0]).freeze()).is_ok());
    }

    #[test]
    fn an_unreadable_tick_still_has_a_position() {
        let mut body = BytesMut::new();
        [0.0, 0.0, 1.0, 70.0, 2.0].iter().for_each(|&v| body.write_f32(v));
        let input = auth_input(body.freeze()).unwrap();
        assert_eq!(input.position, [1.0, 70.0, 2.0]);
        assert!(input.block_actions.is_empty());
    }

    #[test]
    fn game_rules_use_a_fixed_width_int() {
        let mut encoded = BytesMut::new();
        GameRule { name: "a", value: RuleValue::Int(300) }.encode(&mut encoded);
        assert_eq!(&encoded[..], [1, b'a', 1, 2, 0x2c, 0x01, 0, 0]);

        let mut encoded = BytesMut::new();
        GameRule { name: "b", value: RuleValue::Bool(true) }.encode(&mut encoded);
        assert_eq!(&encoded[..], [1, b'b', 1, 1, 1]);
    }

    #[test]
    fn position_comes_after_the_rotation() {
        let mut body = BytesMut::new();
        [1.0, 2.0, 16.5, 70.0, -3.25, 9.0].iter().for_each(|&value| body.write_f32(value));
        assert_eq!(auth_input(body.freeze()).unwrap().position, [16.5, 70.0, -3.25]);
    }

    #[test]
    fn short_input_is_an_error() {
        assert!(auth_input(Bytes::from_static(&[0; 8])).is_err());
    }

    #[test]
    fn start_game_has_ten_flags_between_tick_range_and_base_version() {
        let packet = StartGamePacket {
            permissions: 0x7f,
            chunk_tick_range: 4,
            base_game_version: Bytes::from_static(b"*"),
            ..Default::default()
        };
        let mut encoded = BytesMut::new();
        packet.encode(&mut encoded);

        let marker: &[u8] = &[0x7f, 4, 0, 0, 0];
        let flags = marker.len() + encoded.windows(marker.len()).position(|w| w == marker).unwrap();
        assert_eq!(encoded[flags..flags + 10], [0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(encoded[flags + 10..flags + 12], [1, b'*']);
    }

    /// A client's sound ends with where it fires, which BDS's clients send; left unread, the
    /// packet had a byte over and every one was dropped.
    #[test]
    fn a_client_sound_reads_where_it_fires() {
        let sound = ClientSoundPacket {
            sound: Bytes::from_static(b"swim"),
            fire_at: Some([1.0, 2.0, 3.0]),
            ..Default::default()
        };
        for sound in [sound.clone(), ClientSoundPacket { fire_at: None, ..sound }] {
            let mut body = BytesMut::new();
            sound.encode(&mut body);
            let mut r = Reader::new(body.freeze());
            assert_eq!(ClientSoundPacket::decode(&mut r).unwrap(), sound);
            assert_eq!(r.remaining(), 0);
        }
    }
}
