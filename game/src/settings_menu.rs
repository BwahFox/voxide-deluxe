use psx_mc::{Block, Card};
use psx_settings::{CardError, Profile};

/// A second press confirms formatting a blank card. A directory that has
/// appeared since the prompt means the player needs to start a fresh save.
/// Both settings and staged world saves discard the prompt on this error.
#[inline]
#[optimize(size)]
pub fn prepare_card<B: Block>(card: &mut Card<B>, format_ok: bool) -> psx_mc::Result<()> {
    match (card.is_formatted()?, format_ok) {
        (true, false) => Ok(()),
        (false, false) => Err(psx_mc::Error::NotFormatted),
        (false, true) => card.format(),
        (true, true) => Err(psx_mc::Error::Exists),
    }
}

/// A change to one named profile of the file (see `write_profile`).
type Edit<'a, const ACTIONS: usize, const SCORES: usize> =
    Option<(&'a [u8; NAME], Option<&'a Profile<ACTIONS, SCORES>>)>;

/// What one press of SAVE SETTINGS did to the card.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CardSave {
    Saved,
    /// The card has no directory and was left untouched. Pressing SAVE
    /// SETTINGS again, which is the player's answer to the prompt, formats it.
    BlankCard,
    CardChanged,
    Full,
    Failed,
}

// The file: the one record every build reads, padded to PROFILES_AT, then the
// splitscreen game's profiles: "VXPF" and SLOTS slots of SLOT bytes (0 free or
// 1 used, 1 the name, 9 a record like the first). A file with no profiles ends
// after its record, as it always did.
pub const NAME: usize = 8;
pub const SLOTS: usize = 8;
pub const SLOT: usize = 64;
const PROFILES_AT: usize = 124;
const PROFILES_MAGIC: [u8; 4] = *b"VXPF";
const LIST_AT: usize = PROFILES_AT + 4;
const FILE_LEN: usize = LIST_AT + SLOTS * SLOT;

/// Read the file's record, whatever follows it.
#[inline(never)]
#[optimize(size)]
pub fn load_from_card<B: Block, const ACTIONS: usize, const SCORES: usize>(
    card: &mut Card<B>,
    name: &str,
) -> Option<Profile<ACTIONS, SCORES>> {
    let mut bytes = [0u8; FILE_LEN];
    let len = card.read(name, &mut bytes).ok()?;
    Profile::decode(&bytes[..len.min(PROFILES_AT)]).ok()
}

/// The slots of the file on the card, all free if it has none.
#[cfg(feature = "duo")]
pub fn read_profiles<B: Block>(card: &mut Card<B>, name: &str, out: &mut [u8; SLOTS * SLOT]) {
    let mut bytes = [0u8; FILE_LEN];
    let len = card.read(name, &mut bytes).unwrap_or(0);
    if len == FILE_LEN && bytes[PROFILES_AT..LIST_AT] == PROFILES_MAGIC {
        out.copy_from_slice(&bytes[LIST_AT..]);
    } else {
        out.fill(0);
    }
}

/// Fill one slot.
#[cfg(feature = "duo")]
pub fn put_profile<const ACTIONS: usize, const SCORES: usize>(
    slot: &mut [u8],
    name: &[u8; NAME],
    p: &Profile<ACTIONS, SCORES>,
) {
    slot.fill(0);
    slot[0] = 1;
    slot[1..1 + NAME].copy_from_slice(name);
    let _ = p.encode(&mut slot[1 + NAME..]);
}

/// Write a profile file with the game's grass-block card icon. The profiles of
/// the file it replaces stay in it, with `edit` made to them: a name, and its
/// new record or None to delete it.
#[inline(never)]
#[optimize(size)]
fn write_profile<B: Block, const ACTIONS: usize, const SCORES: usize>(
    card: &mut Card<B>,
    name: &str,
    title: &str,
    profile: &Profile<ACTIONS, SCORES>,
    edit: Edit<'_, ACTIONS, SCORES>,
) -> Result<(), CardError> {
    if !card.is_formatted().map_err(CardError::Card)? {
        return Err(CardError::Card(psx_mc::Error::NotFormatted));
    }
    let mut bytes = [0u8; FILE_LEN];
    let had = card.read(name, &mut bytes).unwrap_or(0) == FILE_LEN
        && bytes[PROFILES_AT..LIST_AT] == PROFILES_MAGIC;
    if !had {
        bytes.fill(0);
    }
    let mut len = profile.encode(&mut bytes[..PROFILES_AT]).map_err(CardError::Codec)?;
    if had {
        len = FILE_LEN;
    }
    #[cfg(feature = "duo")]
    if let Some((who, new)) = edit {
        bytes[PROFILES_AT..LIST_AT].copy_from_slice(&PROFILES_MAGIC);
        len = FILE_LEN;
        let list = &mut bytes[LIST_AT..];
        let at = |list: &[u8], i: usize| list[i * SLOT] == 1 && list[i * SLOT + 1..i * SLOT + 1 + NAME] == *who;
        let old = (0..SLOTS).find(|&i| at(list, i));
        match (old.or_else(|| (0..SLOTS).find(|&i| list[i * SLOT] != 1)), new) {
            (Some(i), Some(p)) => put_profile(&mut list[i * SLOT..(i + 1) * SLOT], who, p),
            (None, Some(_)) => return Err(CardError::Card(psx_mc::Error::NoSpace)),
            _ => {
                if let Some(i) = old {
                    list[i * SLOT] = 0;
                }
            }
        }
    }
    #[cfg(not(feature = "duo"))]
    let _ = edit;
    let icon = crate::card_icon::grass_block();
    card.write_with_icon(name, title, &bytes[..len], &icon)
        .map_err(CardError::Card)
}

/// Keep the rare confirmation path separate so both paths share the profile
/// writer and card probe in the size-optimized guest.
#[inline(never)]
#[optimize(size)]
fn save_confirmed<B: Block, const ACTIONS: usize, const SCORES: usize>(
    card: &mut Card<B>,
    name: &str,
    title: &str,
    profile: &Profile<ACTIONS, SCORES>,
    edit: Edit<'_, ACTIONS, SCORES>,
) -> Result<(), CardError> {
    prepare_card(card, true).map_err(CardError::Card)?;
    write_profile(card, name, title, profile, edit)
}

/// Write the profile to the card. A blank card is refused and left alone
/// until `format_ok`, so the first press asks and the second formats, the
/// same two-step the world's SAVE TO CARD uses.
#[optimize(size)]
#[cfg_attr(feature = "duo", allow(dead_code))]
pub fn save_to_card<B: Block, const ACTIONS: usize, const SCORES: usize>(
    card: &mut Card<B>,
    name: &str,
    title: &str,
    profile: &Profile<ACTIONS, SCORES>,
    format_ok: bool,
) -> CardSave {
    save_with(card, name, title, profile, None, format_ok)
}

/// [`save_to_card`] with a change to the profiles after the record.
#[optimize(size)]
pub fn save_with<B: Block, const ACTIONS: usize, const SCORES: usize>(
    card: &mut Card<B>,
    name: &str,
    title: &str,
    profile: &Profile<ACTIONS, SCORES>,
    edit: Edit<'_, ACTIONS, SCORES>,
    format_ok: bool,
) -> CardSave {
    // The ordinary settings save already probes for a blank card.
    let result = if format_ok {
        save_confirmed(card, name, title, profile, edit)
    } else {
        write_profile(card, name, title, profile, edit)
    };
    match result {
        Ok(()) => CardSave::Saved,
        Err(CardError::Card(psx_mc::Error::NotFormatted)) => CardSave::BlankCard,
        Err(CardError::Card(psx_mc::Error::Exists)) if format_ok => CardSave::CardChanged,
        Err(CardError::Card(psx_mc::Error::NoSpace)) => CardSave::Full,
        Err(_) => CardSave::Failed,
    }
}
