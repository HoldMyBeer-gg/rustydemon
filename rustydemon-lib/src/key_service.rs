// Not yet moved to checked indexing and arithmetic.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use hex_literal::hex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

/// Decryption key table for CASC BLTE blocks.
///
/// Keys are indexed by the 64-bit TACT key name embedded in encrypted blocks.
/// Each entry is the corresponding 16-byte (128-bit) Salsa20 decryption key.
///
/// This table is populated from the known public TACT key set, covering
/// Overwatch, World of Warcraft, and several other titles.  Additional keys
/// discovered in-game can be added to [`KNOWN_KEYS`] below, or injected at
/// runtime via [`load_keys_from_str`] / [`load_keys_from_file`].
static KEY_TABLE: OnceLock<HashMap<u64, [u8; 16]>> = OnceLock::new();

/// Runtime-added keys (loaded from user-supplied key files).
static RUNTIME_KEYS: OnceLock<RwLock<HashMap<u64, [u8; 16]>>> = OnceLock::new();

fn runtime_keys() -> &'static RwLock<HashMap<u64, [u8; 16]>> {
    RUNTIME_KEYS.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Look up a Salsa20 decryption key by the 64-bit TACT key name.
///
/// Checks the compiled-in key table first, then any runtime-loaded keys.
/// Returns `None` when the key is unknown.
pub fn get_key(name: u64) -> Option<[u8; 16]> {
    if let Some(k) = KEY_TABLE.get_or_init(build_table).get(&name) {
        return Some(*k);
    }
    runtime_keys().read().unwrap().get(&name).copied()
}

/// Returns `true` if the given TACT key name is present in either table.
pub fn has_key(name: u64) -> bool {
    get_key(name).is_some()
}

/// Parse and load TACT keys from a string in the standard wowdev format.
///
/// Each non-blank, non-comment line must contain exactly two whitespace-separated
/// hex tokens:
///
/// ```text
/// # comment
/// FB680CB6A8BF81F3 62D90EFA7F36D71C398AE2F1FE37BDB9
/// ```
///
/// Lines that don't match the expected format are silently skipped.
/// Returns the number of keys successfully inserted (duplicates count once each).
pub fn load_keys_from_str(text: &str) -> usize {
    let mut map = runtime_keys().write().unwrap();
    let mut count = 0usize;
    for (name, key) in parse_keys(text) {
        map.insert(name, key);
        count += 1;
    }
    count
}

/// Parse a wowdev-format key list into (name, key) pairs.
///
/// Skips blank lines, `#` comments, and any line that doesn't hold exactly two
/// well-formed hex tokens (16-char name + 32-char value).  Shared by the
/// runtime loader and the compiled-in D4 table so both accept the same format.
fn parse_keys(text: &str) -> Vec<(u64, [u8; 16])> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Accept both space-separated and semicolon-separated formats.
        let parts: Vec<&str> = if line.contains(';') {
            line.splitn(2, ';').collect()
        } else {
            line.splitn(2, char::is_whitespace).collect()
        };
        if parts.len() != 2 {
            continue;
        }
        let name_hex = parts[0].trim();
        let key_hex = parts[1].trim();
        if name_hex.len() != 16 || key_hex.len() != 32 {
            continue;
        }
        let name = match u64::from_str_radix(name_hex, 16) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let mut key = [0u8; 16];
        let mut ok = true;
        for (i, chunk) in key_hex.as_bytes().chunks(2).enumerate() {
            let s = match std::str::from_utf8(chunk) {
                Ok(s) => s,
                Err(_) => {
                    ok = false;
                    break;
                }
            };
            match u8::from_str_radix(s, 16) {
                Ok(b) => key[i] = b,
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            out.push((name, key));
        }
    }
    out
}

/// Load TACT keys from a file on disk.
///
/// The file format is identical to [`load_keys_from_str`]: the standard
/// wowdev space-separated hex format used by
/// <https://github.com/wowdev/TACTKeys>.
///
/// Returns the number of keys successfully loaded.
pub fn load_keys_from_file(path: &Path) -> std::io::Result<usize> {
    let text = std::fs::read_to_string(path)?;
    Ok(load_keys_from_str(&text))
}

// ── User-supplied key file ─────────────────────────────────────────────────────

/// Filename looked for inside the per-user config directory.
pub const USER_KEY_FILE: &str = "tact.keys";

/// Environment variable that overrides the key-file location outright.
pub const KEY_FILE_ENV: &str = "RUSTYDEMON_TACT_KEYS";

/// Resolve the per-user TACT key file from a set of environment variables.
///
/// Split out from [`user_key_file`] so the platform rules are testable without
/// mutating the real process environment.  Resolution order:
///
/// 1. `RUSTYDEMON_TACT_KEYS`: absolute path to the key file itself.
/// 2. Windows: `%APPDATA%\rustydemon\tact.keys`
/// 3. macOS: `$HOME/Library/Application Support/rustydemon/tact.keys`
/// 4. Otherwise: `$XDG_CONFIG_HOME/rustydemon/tact.keys`, falling back to
///    `$HOME/.config/rustydemon/tact.keys`.
///
/// Returns `None` when none of the required variables are set.
pub fn user_key_file_from_env(
    var: &dyn Fn(&str) -> Option<String>,
    windows: bool,
    macos: bool,
) -> Option<PathBuf> {
    if let Some(explicit) = var(KEY_FILE_ENV).filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(explicit));
    }

    let dir = if windows {
        PathBuf::from(var("APPDATA").filter(|s| !s.is_empty())?)
    } else if macos {
        PathBuf::from(var("HOME").filter(|s| !s.is_empty())?)
            .join("Library")
            .join("Application Support")
    } else if let Some(xdg) = var("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(xdg)
    } else {
        PathBuf::from(var("HOME").filter(|s| !s.is_empty())?).join(".config")
    };

    Some(dir.join("rustydemon").join(USER_KEY_FILE))
}

/// The per-user TACT key file for this platform, if it can be resolved.
///
/// The path is returned whether or not the file exists: callers that want to
/// show it to the user (e.g. "drop your keys here") need it either way.
pub fn user_key_file() -> Option<PathBuf> {
    user_key_file_from_env(
        &|k| std::env::var(k).ok(),
        cfg!(target_os = "windows"),
        cfg!(target_os = "macos"),
    )
}

/// Load the per-user key file if it exists.
///
/// Best-effort by design: a missing file is the normal case, and an unreadable
/// or malformed one must never stop the app from opening archives. Returns the
/// path and key count only when keys were actually loaded.
pub fn load_user_keys() -> Option<(PathBuf, usize)> {
    let path = user_key_file()?;
    if !path.is_file() {
        return None;
    }
    match load_keys_from_file(&path) {
        Ok(n) if n > 0 => Some((path, n)),
        _ => None,
    }
}

// ── Key table ──────────────────────────────────────────────────────────────────

/// All known (key_name, key_bytes) pairs.
///
/// Add newly discovered keys here.  The `hex!` macro converts the string
/// literals at compile time with zero runtime overhead.
const KNOWN_KEYS: &[(u64, [u8; 16])] = &[
    // ── Overwatch (hardcoded) ──────────────────────────────────────────────
    (0xFB680CB6A8BF81F3, hex!("62D90EFA7F36D71C398AE2F1FE37BDB9")),
    (0x402CD9D8D6BFED98, hex!("AEB0EADEA47612FE6C041A03958DF241")),
    // ── Overwatch (streamed) ───────────────────────────────────────────────
    (0xDBD3371554F60306, hex!("34E397ACE6DD30EEFDC98A2AB093CD3C")),
    (0x11A9203C9881710A, hex!("2E2CB8C397C2F24ED0B5E452F18DC267")),
    (0xA19C4F859F6EFA54, hex!("0196CB6F5ECBAD7CB5283891B9712B4B")),
    (0x87AEBBC9C4E6B601, hex!("685E86C6063DFDA6C9E85298076B3D42")),
    (0xDEE3A0521EFF6F03, hex!("AD740CE3FFFF9231468126985708E1B9")),
    (0x8C9106108AA84F07, hex!("53D859DDA2635A38DC32E72B11B32F29")),
    (0x49166D358A34D815, hex!("667868CD94EA0135B9B16C93B1124ABA")),
    (0x1463A87356778D14, hex!("69BD2A78D05C503E93994959B30E5AEC")),
    (0x5E152DE44DFBEE01, hex!("E45A1793B37EE31A8EB85CEE0EEE1B68")),
    (0x9B1F39EE592CA415, hex!("54A99F081CAD0D08F7E336F4368E894C")),
    (0x24C8B75890AD5917, hex!("31100C00FDE0CE18BBB33F3AC15B309F")),
    (0xEA658B75FDD4890F, hex!("DEC7A4E721F425D133039895C36036F8")),
    (0x026FDCDF8C5C7105, hex!("8F41809DA55366AD416D3C337459EEE3")),
    (0xCAE3FAC925F20402, hex!("98B78E8774BF275093CB1B5FC714511B")),
    (0x061581CA8496C80C, hex!("DA2EF5052DB917380B8AA6EF7A5F8E6A")),
    (0xBE2CB0FAD3698123, hex!("902A1285836CE6DA5895020DD603B065")),
    (0x57A5A33B226B8E0A, hex!("FDFC35C99B9DB11A326260CA246ACB41")),
    (0x42B9AB1AF5015920, hex!("C68778823C964C6F247ACC0F4A2584F8")),
    (0x4F0FE18E9FA1AC1A, hex!("89381C748F6531BBFCD97753D06CC3CD")),
    (0x7758B2CF1E4E3E1B, hex!("3DE60D37C664723595F27C5CDBF08BFA")),
    (0xE5317801B3561125, hex!("7DD051199F8401F95E4C03C884DCEA33")),
    (0x16B866D7BA3A8036, hex!("1395E882BF25B481F61A4D621141DA6E")),
    (0x11131FFDA0D18D30, hex!("C32AD1B82528E0A456897B3CE1C2D27E")),
    (0xCAC6B95B2724144A, hex!("73E4BEA145DF2B89B65AEF02F83FA260")),
    (0xB7DBC693758A5C36, hex!("BC3A92BFE302518D91CC30790671BF10")),
    (0x90CA73B2CDE3164B, hex!("5CBFF11F22720BACC2AE6AAD8FE53317")),
    (0x6DD3212FB942714A, hex!("E02C1643602EC16C3AE2A4D254A08FD9")),
    (0x11DDB470ABCBA130, hex!("66198766B1C4AF7589EFD13AD4DD667A")),
    (0x5BEF27EEE95E0B4B, hex!("36BCD2B551FF1C84AA3A3994CCEB033E")),
    (0x9359B46E49D2DA42, hex!("173D65E7FCAE298A9363BD6AA189F200")),
    (0x1A46302EF8896F34, hex!("8029AD5451D4BC18E9D0F5AC449DC055")),
    (0x693529F7D40A064C, hex!("CE54873C62DAA48EFF27FCC032BD07E3")),
    (0x388B85AEEDCB685D, hex!("D926E659D04A096B24C19151076D379A")),
    // ── World of Warcraft (streamed) ───────────────────────────────────────
    (0xE07E107F1390A3DF, hex!("290D27B0E871F8C5B14A14E514D0F0D9")),
    (0xFA505078126ACB3E, hex!("BDC51862ABED79B2DE48C8E7E66C6200")),
    (0xFF813F7D062AC0BC, hex!("AA0B5C77F088CCC2D39049BD267F066D")),
    (0xD1E9B5EDF9283668, hex!("8E4A2579894E38B4AB9058BA5C7328EE")),
    (0xB76729641141CB34, hex!("9849D1AA7B1FD09819C5C66283A326EC")),
    (0xFFB9469FF16E6BF8, hex!("D514BD1909A9E5DC8703F4B8BB1DFD9A")),
    (0x23C5B5DF837A226C, hex!("1406E2D873B6FC99217A180881DA8D62")),
    (0xE2854509C471C554, hex!("433265F0CDEB2F4E65C0EE7008714D9E")),
    (0x8EE2CB82178C995A, hex!("DA6AFC989ED6CAD279885992C037A8EE")),
    (0x5813810F4EC9B005, hex!("01BE8B43142DD99A9E690FAD288B6082")),
    (0x7F9E217166ED43EA, hex!("05FC927B9F4F5B05568142912A052B0F")),
    (0xC4A8D364D23793F7, hex!("D1AC20FD14957FABC27196E9F6E7024A")),
    (0x40A234AEBCF2C6E5, hex!("C6C5F6C7F735D7D94C87267FA4994D45")),
    (0x9CF7DFCFCBCE4AE5, hex!("72A97A24A998E3A5500F3871F37628C0")),
    (0x4E4BDECAB8485B4F, hex!("3832D7C42AAC9268F00BE7B6B48EC9AF")),
    (0x94A50AC54EFF70E4, hex!("C2501A72654B96F86350C5A927962F7A")),
    (0xBA973B0E01DE1C2C, hex!("D83BBCB46CC438B17A48E76C4F5654A3")),
    (0x494A6F8E8E108BEF, hex!("F0FDE1D29B274F6E7DBDB7FF815FE910")),
    (0x918D6DD0C3849002, hex!("857090D926BB28AEDA4BF028CACC4BA3")),
    (0x0B5F6957915ADDCA, hex!("4DD0DC82B101C80ABAC0A4D57E67F859")),
    (0x794F25C6CD8AB62B, hex!("76583BDACD5257A3F73D1598A2CA2D99")),
    (0xA9633A54C1673D21, hex!("1F8D467F5D6D411F8A548B6329A5087E")),
    (0x5E5D896B3E163DEA, hex!("8ACE8DB169E2F98AC36AD52C088E77C1")),
    (0x0EBE36B5010DFD7F, hex!("9A89CC7E3ACB29CF14C60BC13B1E4616")),
    (0x01E828CFFA450C0F, hex!("972B6E74420EC519E6F9D97D594AA37C")),
    (0x4A7BD170FE18E6AE, hex!("AB55AE1BF0C7C519AFF028C15610A45B")),
    (0x69549CB975E87C4F, hex!("7B6FA382E1FAD1465C851E3F4734A1B3")),
    (0x460C92C372B2A166, hex!("946D5659F2FAF327C0B7EC828B748ADB")),
    (0x8165D801CCA11962, hex!("CD0C0FFAAD9363EC14DD25ECDD2A5B62")),
    (0xA3F1C999090ADAC9, hex!("B72FEF4A01488A88FF02280AA07A92BB")),
    (0x094E9A0474876B98, hex!("E533BB6D65727A5832680D620B0BC10B")),
    (0x3DB25CB86A40335E, hex!("02990B12260C1E9FDD73FE47CBAB7024")),
    (0x0DCD81945F4B4686, hex!("1B789B87FB3C9238D528997BFAB44186")),
    (0x486A2A3A2803BE89, hex!("32679EA7B0F99EBF4FA170E847EA439A")),
    (0x71F69446AD848E06, hex!("E79AEB88B1509F628F38208201741C30")),
    (0x211FCD1265A928E9, hex!("A736FBF58D587B3972CE154A86AE4540")),
    (0x0ADC9E327E42E98C, hex!("017B3472C1DEE304FA0B2FF8E53FF7D6")),
    (0xBAE9F621B60174F1, hex!("38C3FB39B4971760B4B982FE9F095014")),
    (0x34DE1EEADC97115E, hex!("2E3A53D59A491E5CD173F337F7CD8C61")),
    (0x32690BF74DE12530, hex!("A2556210AE5422E6D61EDAAF122CB637")),
    (0xBF3734B1DCB04696, hex!("48946123050B00A7EFB1C029EE6CC438")),
    (0x74F4F78002A5A1BE, hex!("C14EEC8D5AEEF93FA811D450B4E46E91")),
    (0x78482170E4CFD4A6, hex!("768540C20A5B153583AD7F53130C58FE")),
    (0xB1EB52A64BFAF7BF, hex!("458133AA43949A141632C4F8596DE2B0")),
    (0xFC6F20EE98D208F6, hex!("57790E48D35500E70DF812594F507BE7")),
    (0x402CFABF2020D9B7, hex!("67197BCD9D0EF0C4085378FAA69A3264")),
    (0x6FA0420E902B4FBE, hex!("27B750184E5329C4E4455CBD3E1FD5AB")),
    (0x1076074F2B350A2D, hex!("88BF0CD0D5BA159AE7CB916AFBE13865")),
    (0x816F00C1322CDF52, hex!("6F832299A7578957EE86B7F9F15B0188")),
    (0xDDD295C82E60DB3C, hex!("3429CC5927D1629765974FD9AFAB7580")),
    (0x83E96F07F259F799, hex!("91F7D0E7A02CDE0DE0BD367FABCB8A6E")),
    (0x49FBFE8A717F03D5, hex!("C7437770CF153A3135FA6DC5E4C85E65")),
    (0xC1E5D7408A7D4484, hex!("A7D88E52749FA5459D644523F8359651")),
    (0xE46276EB9E1A9854, hex!("CCCA36E302F9459B1D60526A31BE77C8")),
    (0xD245B671DD78648C, hex!("19DCB4D45A658B54351DB7DDC81DE79E")),
    (0x4C596E12D36DDFC3, hex!("B8731926389499CBD4ADBF5006CA0391")),
    (0x0C9ABD5081C06411, hex!("25A77CD800197EE6A32DD63F04E115FA")),
    (0x3C6243057F3D9B24, hex!("58AE3E064210E3EDF9C1259CDE914C5D")),
    (0x7827FBE24427E27D, hex!("34A432042073CD0B51627068D2E0BD3E")),
    (0xFAF9237E1186CF66, hex!("AE787840041E9B4198F479714DAD562C")),
    (0x0B68A7AF5F85F7EE, hex!("27AA011082F5E8BBBD71D1BA04F6ABA4")),
    (0x01531713C83FCC39, hex!("E788444360C69DA0EA617D1D9A779DB4")),
    (0x76E4F6739A35E8D7, hex!("05CF276722E7165C5A4F6595256A0BFB")),
    (0x66033F28DC01923C, hex!("9F9519861490C5A9FFD4D82A6D0067DB")),
    (0xFCF34A9B05AE7E6A, hex!("E7C2C8F77E30AC240F39EC23971296E5")),
    (0xE2F6BD41298A2AB9, hex!("C5DC1BB43B8CF3F085D6986826B928EC")),
    (0x14C4257E557B49A1, hex!("064A9709F42D50CB5F8B94BC1ACFDD5D")),
    (0x1254E65319C6EEFF, hex!("79D2B3D1CCB015474E7158813864B8E6")),
    (0xC8753773ADF1174C, hex!("1E0E37D42EE5CE5E8067F0394B0905F2")),
    (0x2170BCAA9FA96E22, hex!("6DDA6D48D72DC8005DB9DC15368D35BC")),
    (0x75485627AA225F4D, hex!("8B7FD50CBACF3328B7C4C52051910AA4")),
    (0x08717B15BF3C7955, hex!("4B06BF9D17663CEB3312EA3C69FBC5DD")),
    (0xD19DCF7ACA8D96D6, hex!("520421C1070D930C045516D231C9D442")),
    (0x9FD609902B4B2E07, hex!("ABE0C5F9C123E6E24E7BEA43C2BF00AC")),
    (0xCB26B441FAE4C8CD, hex!("2AF37F82884CE97BBBA76113D050F853")),
    (0xA98C7594F55C02F0, hex!("EEDB77473B721DED6204A976C9A661E7")),
    (0x259EE68CD9E76DBA, hex!("465D784F1019661CCF417FE466801283")),
    (0x6A026290FBDB3754, hex!("3D2D620850A6765DD591224F605B949A")),
    (0xCF72FD04608D36ED, hex!("A0A889976D02FA8D00F7AF0017AD721F")),
    (0x17F07C2E3A45DB3D, hex!("6D3886BDB91E715AE7182D9F3A08F2C9")),
    (0xDFAB5841B87802B5, hex!("F37E96ED8A1F8D852F075DDE37C71327")),
    (0xC050FA06BB0538F6, hex!("C552F5D0B72231502D2547314E6015F7")),
    (0xAB5CDD3FC321831F, hex!("E1384F5B06EBBCD333695AA6FFC68318")),
    (0xA7B7D1F12395040E, hex!("36AD3B31273F1EBCEE8520AAA74B12F2")),
    (0x83A2AB72DD8AE992, hex!("023CFF062B19A529B9F14F9B7AAAC5BB")),
    (0xBEAF567CC45362F0, hex!("8BD3ED792405D9EE742BF6AFA944578A")),
    (0x7BB3A77FD8D14783, hex!("4C94E3609CFE0A82000A0BD46069AC6F")),
    (0x8F4098E2470FE0C8, hex!("AA718D1F1A23078D49AD0C606A72F3D5")),
    (0x6AC5C837A2027A6B, hex!("B0B7CE091763D15E7F69A8E2342CDD7C")),
    (0x302AAD8B1F441D95, hex!("24B86438CF02538649E5BA672FD5993A")),
    (0x5C909F00088734B9, hex!("CFA2176F2ECC15F14A97F83B6D307C71")),
    (0xF785977C76DE9C77, hex!("7F3C1951F5283A18C1C6D45B6867B51A")),
    (0x1CDAF3931871BEC3, hex!("66B4D34A3AF30E5EB7F414F6C30AAF4F")),
    (0x814E1AB43F3F9345, hex!("B65E2A63A116AA251FA5D7B0BAABF778")),
    (0x1FBE97A317FFBEFA, hex!("BD71F78D43117C68724BB6E0D9577E08")),
    (0x30581F81528FB27C, hex!("72D452EFB993B1301FF58AA89B188F14")),
    (0xD134F430A45C1CF2, hex!("543DA784D4BD2428CFB5EBFEBA762A90")),
    (0xEA6C3B8F210A077F, hex!("D7564A32BA6E66751BBDA303AF383846")),
    (0x4A738212694AD0B6, hex!("CE82AF83F39A0AF349C85EC6A153B2BF")),
    (0x0A096FB251CFF471, hex!("05C75912ECFF040F85FB4697C99C7703")),
    (0x32B62CF10571971F, hex!("18B83FDD5E4B397FB89BB5724675CCBA")),
    (0xB408D6CDE8E0D4C1, hex!("26FF98806A33ADE74EBBCBE51147B79B")),
    (0x1DBE03EF5A0059E1, hex!("D63B263CB1C7E85623CC425879CC592D")),
    (0x29D08CEA080FDB84, hex!("065132A6428B19DFCB2B68948BE958F5")),
    (0x3FE91B3FD7F18B37, hex!("C913B1C20DAEC804E9F8D3527F2A05F7")),
    (0xF7BECC6682B9EF36, hex!("43C516580D31E945F24BF05BE25F6DC7")),
    (0xDCB5C5DC78520BD6, hex!("EA639F09F0134D0498E8427B2BF1245B")),
    (0x566DF4A5A9E3341F, hex!("D7016188DC431ED342C1DF10AC35243B")),
    (0x9183F8AAA603704D, hex!("EFDD3E80BEEAD6B18644B1ED5EF27154")),
    (0x856D38B447512C51, hex!("9F8582A30CF56D1296E84E507FE26598")),
    (0x1D0614B43A9D6DF9, hex!("1847398AE16C0869C8DA6BA284BA6351")),
    (0x19742EF8BC509417, hex!("96CE130BB554C9C3990F4D288FC268F7")),
    (0x0A88670B2C572700, hex!("F13D34D5B2A37F634F0A806058009E85")),
    (0xDA2615B5C0237D39, hex!("83CBFFFF31B953FED8741A2AA633DEAC")),
    (0xB6FF5BC63B2F8172, hex!("8EEF0C2557508385A82C759F90F64B09")),
    (0x90E01E041D38A8B0, hex!("177ACE267F192EF66781F38A6D9CA587")),
    (0x8FD76F6044F9AAB1, hex!("BE406D7041D1AAF4FB333F8C685F598C")),
    (0x40377D9CE69C6E30, hex!("BD9A873E2EEC420BE01AF4DD01B06672")),
    (0xFDEE9569100B1D53, hex!("D74729112732728ED33FA88DF0E8839B")),
    (0x4F68D9D5A1918F0D, hex!("4B1D03B4F55CE7C065BF0D6EDBCA8954")),
    (0x99882D68AADCFA6D, hex!("81369F7FCFCDC8FCD8809575C180AE04")),
    (0x02CC0FC116A9C190, hex!("87549A9C440CC782B3BE065852AEA70E")),
    (0xBC5C79FC6E592D81, hex!("C70B768131515E382C9084489CB0B2A7")),
    (0xC737DD0E709977BD, hex!("D69A4B2F4F27044C9F7A3FE5B6131E3B")),
    (0x33C93E43A1846B30, hex!("AC81CF1E4083302B7BA7D692213B2F65")),
    (0x240745D093CEBD04, hex!("7E76AEF0BE825D9610DE070A3753C229")),
    (0xED4224DDF3776EB0, hex!("795B1C3735F7971D5D6373B0FD1976EA")),
    (0x60C7EDA6A7BCDED0, hex!("8B42DEFA9E04A28841D3824DD095AEB3")),
    (0x6CD8165A18D613CA, hex!("CD86A3ED4D8DE1C119B3D5FEB0DC6FE9")),
    (0x3B5D811B6C4B0987, hex!("8F03F16ACDC46A038BF1AC8C935C9EF9")),
    (0x2513CE4CF5A5DACB, hex!("54ADA72DF483B81057551C2063A7D543")),
    (0xCE6A8C3E23432875, hex!("3D264E57D0AA757BDCF6EDE5112F196B")),
    (0x7778A0E0914354FA, hex!("92DC776A58C39DD3308DCEB494F3A444")),
    (0xC4E751C98189FA5B, hex!("50434829A36BB20A402696F4FB554B2B")),
    (0xF30F2C1A6FEEF618, hex!("6F9D752DF8A7C594E90F62FEA68577DE")),
    (0x428811AD4C462334, hex!("AEAD73A70361D56CD5123A5E20BC754A")),
    (0x39044914C846DB5F, hex!("F7037B324CAC658684944FB287241C24")),
    (0x98D3909D3C2358A9, hex!("8553AB1E4C4A86052B3D66AA0FA13937")),
    (0x7412D6BD04C6686D, hex!("F89B4A51AF08ADFBE4CFF8EBEBEDA55A")),
    (0x598F3D6BC8233EA5, hex!("050E9283C3CE59F4A7BFDABA6689C5D2")),
    (0x943AE6AC59D361D9, hex!("EA29E5A036D98CD3BC308783D5CE97EB")),
    (0xFC9637CDB85FD83E, hex!("195217A10DC5379ED8768751A7DA6C0E")),
    (0x47FEFED7D7CE2893, hex!("6254F2D8ADEEA548BDCCF523C8907D23")),
    (0xF23FDEAD4B55445F, hex!("02D83352E27D4324643E91CE93CFEF3A")),
    (0xC50DE5DE7388AF03, hex!("95025DEC854DBA5C3382BBC431227031")),
    (0xBC2FB09C6452F082, hex!("2863AEE82102C9E0E5BBDF7F3A15B03E")),
    (0x89E1427153BD4A31, hex!("2D0063A14D6907E8F117EA79C94E9048")),
    (0xBF7B1B1DB3CE52B1, hex!("731F3626D9627D3349C68995C8CA7303")),
    (0xF04F377D7BD10A5E, hex!("251876C9F699AA3AF9B68BDE632388D0")),
    (0xD85B0317B72EB7DB, hex!("85F4E3A42ECFF4A8C610CFFA59B291D7")),
    (0x152155855D497807, hex!("B1165F52629DFB9FD4006F9F1F55CD97")),
    (0xB29C6246918DDF64, hex!("3281AC312100C40FE2923268E1F900FB")),
    (0xAD1D49C129D857CA, hex!("BCDFCF7B1148A601FA3E98972F454C91")),
    (0xA263FE68D73AA3DA, hex!("4E34A82C7514B0326057D68C3E47ACE3")),
    (0x1E04A8DDB3C1DC0B, hex!("F04BCC714CBD05379130230F56F6A1AB")),
    (0x512D18B506449AFC, hex!("A83BBE791A15A4A658E1A02B2CB345C9")),
    (0x4903F480BD987FA9, hex!("C30D496973BB56735EF4DCF475B76BE8")),
    (0x83C9EE5007C286B8, hex!("E249D4588D7BC17B544947D098200556")),
    (0x01A08F7CDA6E8F17, hex!("4CFD6698428976499CADF907F1A38B67")),
    (0xB91972925E37456B, hex!("90E861B92CD403CEB08AAF386696B63B")),
    (0xB2708293A625EE14, hex!("BACE7FC45B788D86625F82AAD1F056A8")),
    (0x1857CBD1054F94CC, hex!("F09835F7DC2FFD68F15522FEA7C733BD")),
    (0xE791BF82C9499456, hex!("E1C5CD6D07D7F1266A80258F4109FA9E")),
    (0x8E202FAB57DFD542, hex!("83D2C70E906AF9740234B53792F8554A")),
    (0x37800F07285A7BC9, hex!("AC4B02473451BC2FC045BBFB176BED62")),
    (0x1B8739F92CDAD324, hex!("64F69829A25ED786A862AD3C8AD208B4")),
    (0x0947962739D1A90A, hex!("47E132A362E2F7A2DB7BF9240B85AFE0")),
    (0xCDD717BF616F1282, hex!("ACAD2BC932F849C1617DA0D6BA1E6C6D")),
    (0xA8BBCCA0A621E518, hex!("58886416E7F9A6A9D9CB721229B69496")),
    (0x7D38C6BF343CAB32, hex!("83A61059E4628FDF22FF68C2555DDCD4")),
    (0xD01FFF442611F3C0, hex!("9B2D1A34FAB0FBA75DC58F88E8F9A38D")),
    (0x1E4534FEEC561A02, hex!("5C980B6C0FE1CE448F99CA01023C049A")),
    (0x1917CCB5CF95CD5E, hex!("3027648D4D29B4C248F2C5F256568A1B")),
    (0xB9A5FE4AAF12D195, hex!("11DC97DED64BF545056473CB8C53A58A")),
    (0x50F45BF6BC2B387D, hex!("19FD38A660E112C283630820102E4118")),
    (0x103C4D80B653E8C5, hex!("883B853EC85EAABF82DC6D8764957EE6")),
    (0x7FC49C7CDE481335, hex!("1913079B607397D94F61D164B6473B6B")),
    (0x409FC8B6C2286508, hex!("73C56C73AB0FC5A7C15949D0527BAF54")),
    (0x11103693800FE621, hex!("53C9081DEB71585373C8401043C484E6")),
    (0x70AEC09B193DE12B, hex!("1181EB115503888DD1127DB045AB1A90")),
    (0xCAC9A9AD68A71FD3, hex!("1B9017C0DABC23F70E845DFBE99D5F17")),
    (0x6BBB68F40F470401, hex!("15C0DBC6DAF7A8ED41637783EE29D517")),
    (0x7B7CF6626F5CF873, hex!("3BD6A9D4F14D60658B32F4E2D62377C1")),
    (0xA2798DFCB1250E3E, hex!("69A2AD526E17FD9B1EC53B8754368B12")),
    (0x27C95702825CEEA9, hex!("75F90192F6F560E2F58829FCBD4EC59E")),
    (0x4637768B740A71B7, hex!("DDBC1800F9C577509CD7A0C411716E7A")),
    (0x704D91D56DBB8DD9, hex!("BB046C88FD4CBA9321D3DB05CAD77F6F")),
    (0x3C11A51D9EDF7946, hex!("5B70FD640498C46D586652B9C69761A5")),
    (0x0A6701308BD0BCD6, hex!("5FB7717F4790E7928BF265D91A188D9B")),
    (0xA4541C671097D0BD, hex!("30493BBC9D825B1E37D12283EB1ABABC")),
    (0xF294CB91E66CDBA7, hex!("725FA2A76E8A05D1C9F303E45D705085")),
    (0x5157D7ACE0AF2642, hex!("3AC24A02170182F4143D02BA29633BB3")),
];

/// Public D4 (fenris) keys, kept as an editable text file rather than `hex!`
/// literals so they can be diffed, verified, and updated without touching Rust.
/// Baked in at compile time; parsed once when the table is first built.
const EMBEDDED_D4_KEYS: &str = include_str!("../keys/d4.keys");

fn build_table() -> HashMap<u64, [u8; 16]> {
    let mut table: HashMap<u64, [u8; 16]> = KNOWN_KEYS.iter().copied().collect();
    // Fold in the embedded D4 key file.  Reuses the exact same parser as the
    // user-supplied key path, so the file format is guaranteed identical.
    for (name, key) in parse_keys(EMBEDDED_D4_KEYS) {
        table.entry(name).or_insert(key);
    }
    table
}

#[cfg(test)]
mod embedded_d4_key_tests {
    use super::*;

    /// The embedded D4 file must parse and contribute keys to the default
    /// table with no runtime loading.  Guards against a malformed `rustydemon-lib/keys/d4.keys`
    /// (a typo'd line silently drops that key) and against the include_str!
    /// wiring being removed.
    #[test]
    fn embedded_d4_keys_parse_and_are_live() {
        let parsed = parse_keys(EMBEDDED_D4_KEYS);
        assert!(
            parsed.len() >= 8,
            "expected >=8 embedded D4 keys, parsed {}",
            parsed.len()
        );
        // Every parsed pair must be resolvable via the public lookup with a
        // cold table (no load_keys_from_* called).
        for (name, key) in &parsed {
            assert_eq!(get_key(*name), Some(*key), "key {name:016X} not in table");
        }
    }

    /// Spot-check a specific decrypt-verified key so a bad edit to that line is
    /// caught by value, not just count.
    #[test]
    fn known_d4_key_has_expected_value() {
        // EncryptedNameDict-0x09f0c09900c83a1c.dat → decodes to 0xABCD4567.
        assert_eq!(
            get_key(0x1C3A_C800_99C0_F009),
            Some([
                0x9D, 0x77, 0xFE, 0x7C, 0xDE, 0x38, 0x8B, 0xB3, 0x82, 0xE7, 0xFA, 0xBD, 0xAF, 0x0E,
                0xEF, 0xE9
            ])
        );
    }
}

#[cfg(test)]
mod user_key_file_tests {
    use super::*;

    /// Build an env lookup from a fixed list of pairs.
    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn explicit_env_var_wins_on_every_platform() {
        let e = env(&[
            (KEY_FILE_ENV, "/custom/my.keys"),
            ("APPDATA", "C:\\Users\\x\\AppData\\Roaming"),
            ("HOME", "/home/x"),
            ("XDG_CONFIG_HOME", "/home/x/.cfg"),
        ]);
        for (win, mac) in [(false, false), (true, false), (false, true)] {
            assert_eq!(
                user_key_file_from_env(&e, win, mac),
                Some(PathBuf::from("/custom/my.keys")),
                "explicit override must win (windows={win}, macos={mac})"
            );
        }
    }

    #[test]
    fn linux_prefers_xdg_then_falls_back_to_home() {
        let with_xdg = env(&[("XDG_CONFIG_HOME", "/cfg"), ("HOME", "/home/x")]);
        assert_eq!(
            user_key_file_from_env(&with_xdg, false, false),
            Some(PathBuf::from("/cfg/rustydemon/tact.keys"))
        );

        let home_only = env(&[("HOME", "/home/x")]);
        assert_eq!(
            user_key_file_from_env(&home_only, false, false),
            Some(PathBuf::from("/home/x/.config/rustydemon/tact.keys"))
        );
    }

    #[test]
    fn windows_and_macos_use_platform_dirs() {
        // XDG_CONFIG_HOME is set here on purpose: it must be ignored off Linux.
        let e = env(&[
            ("APPDATA", "C:\\Users\\x\\AppData\\Roaming"),
            ("HOME", "/Users/x"),
            ("XDG_CONFIG_HOME", "/should/be/ignored"),
        ]);
        assert_eq!(
            user_key_file_from_env(&e, true, false),
            Some(PathBuf::from(
                "C:\\Users\\x\\AppData\\Roaming/rustydemon/tact.keys"
            ))
        );
        assert_eq!(
            user_key_file_from_env(&e, false, true),
            Some(PathBuf::from(
                "/Users/x/Library/Application Support/rustydemon/tact.keys"
            ))
        );
    }

    #[test]
    fn empty_vars_are_treated_as_unset() {
        // A blank override must not resolve to a relative/empty path.
        let blank = env(&[(KEY_FILE_ENV, ""), ("HOME", "/home/x")]);
        assert_eq!(
            user_key_file_from_env(&blank, false, false),
            Some(PathBuf::from("/home/x/.config/rustydemon/tact.keys"))
        );
        // Nothing set at all → no path.
        assert_eq!(user_key_file_from_env(&env(&[]), false, false), None);
        assert_eq!(user_key_file_from_env(&env(&[]), true, false), None);
    }

    #[test]
    fn load_user_keys_ignores_missing_file() {
        // user_key_file() reads the real env; whatever it resolves to, a
        // nonexistent path must yield None rather than panicking or erroring.
        let missing = std::env::temp_dir().join("rustydemon-definitely-absent.keys");
        assert!(!missing.is_file());
        assert!(load_keys_from_file(&missing).is_err());
    }

    #[test]
    fn keys_from_file_are_visible_to_get_key() {
        // End-to-end: a key loaded from disk must satisfy the same lookup that
        // blte::decode uses, otherwise the whole feature is decorative.
        let dir = std::env::temp_dir().join(format!("rustydemon-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(USER_KEY_FILE);
        // A key name that is not in KNOWN_KEYS.  It must also be private to
        // this test: loaded keys live in a process-global table, and the
        // missing-key tests in `handler` and `blte` rely on
        // C79F0F4C3715500A staying unknown.  Sharing that name made those
        // tests fail whenever this one ran first.
        std::fs::write(
            &path,
            "# comment\n7E57C0DE0000F11E 000102030405060708090A0B0C0D0E0F\n",
        )
        .unwrap();

        assert!(!KEY_TABLE
            .get_or_init(build_table)
            .contains_key(&0x7E57_C0DE_0000_F11E));
        assert_eq!(load_keys_from_file(&path).unwrap(), 1);
        assert_eq!(
            get_key(0x7E57_C0DE_0000_F11E),
            Some([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15])
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overwatch_key_present() {
        let key = get_key(0xFB680CB6A8BF81F3);
        assert!(key.is_some(), "hardcoded Overwatch key should be in table");
    }

    #[test]
    fn unknown_key_absent() {
        assert!(get_key(0x0000000000000000).is_none());
    }

    #[test]
    fn has_key_matches_get_key() {
        assert_eq!(
            has_key(0xFB680CB6A8BF81F3),
            get_key(0xFB680CB6A8BF81F3).is_some()
        );
    }

    #[test]
    fn load_keys_from_str_space_separated() {
        // Use a key name that's definitely not in KNOWN_KEYS.
        let text = "DEADBEEFCAFE1234 0102030405060708090A0B0C0D0E0F10\n";
        let n = load_keys_from_str(text);
        assert_eq!(n, 1);
        let key = get_key(0xDEADBEEFCAFE1234);
        assert_eq!(
            key,
            Some([
                0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E,
                0x0F, 0x10
            ])
        );
    }

    #[test]
    fn load_keys_from_str_semicolon_separated() {
        let text = "AABBCCDDEEFF0011;AABBCCDDEEFF00112233445566778899\n";
        let n = load_keys_from_str(text);
        assert_eq!(n, 1);
        assert!(get_key(0xAABBCCDDEEFF0011).is_some());
    }

    #[test]
    fn load_keys_from_str_skips_comments_and_blanks() {
        let text = "\n# this is a comment\n\nDEADBEEFCAFE5678 0102030405060708090A0B0C0D0E0F10\n";
        let n = load_keys_from_str(text);
        assert_eq!(n, 1);
    }

    #[test]
    fn load_keys_from_str_skips_malformed() {
        // Too short, wrong length, non-hex.
        let text = "TOOSHORT AABBCC\nNOTHEX!! ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ\n";
        let n = load_keys_from_str(text);
        assert_eq!(n, 0);
    }
}
