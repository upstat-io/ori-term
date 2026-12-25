//! Colours by the names that X11 gave them.

use super::Rgb;

/// A name from X11's list, in small letters, which Ghostty, kitty, mintty and X itself read.
pub fn named(text: &str) -> Option<Rgb> {
    let name: String = text.chars().filter(|c| *c != ' ').collect::<String>().replace("grey", "gray");
    if !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
    let word = &name[..name.len() - digits.len()];
    let number = digits.parse::<u8>().ok();
    if word == "gray" && let Some(percent) = number {
        return (percent <= 100).then_some([(percent as f64 * 2.55 + 0.5) as u8; 3]);
    }
    // Every word of a file is looked up here, so the list is searched and not split.
    if word.len() < 3 || is_code(word) {
        return None;
    }
    let blank = |i: usize| X11.as_bytes()[i].is_ascii_whitespace();
    let end = X11.match_indices(word).map(|(i, _)| (i, i + word.len())).find(|(i, end)| blank(i - 1) && blank(*end))?.1;
    let mut words = X11[end..].split_whitespace().take_while(|w| is_code(w));
    let code = match (digits, number) {
        ("", _) => words.next(),
        (_, Some(n @ 1..=4)) if digits.len() == 1 => words.nth(n as usize),
        _ => None,
    };
    super::parse(&format!("#{}", code?))
}

fn is_code(word: &str) -> bool {
    word.len() == 6 && word.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Each name with its colour and, where they exist, the darker four that X11 calls
/// by the name and a number. The hundred grays are computed.
const X11: &str = "
snow fffafa fffafa eee9e9 cdc9c9 8b8989 ghostwhite f8f8ff whitesmoke f5f5f5 gainsboro dcdcdc floralwhite
fffaf0 oldlace fdf5e6 linen faf0e6 antiquewhite faebd7 ffefdb eedfcc cdc0b0 8b8378 papayawhip ffefd5
blanchedalmond ffebcd bisque ffe4c4 ffe4c4 eed5b7 cdb79e 8b7d6b peachpuff ffdab9 ffdab9 eecbad cdaf95 8b7765
navajowhite ffdead ffdead eecfa1 cdb38b 8b795e moccasin ffe4b5 cornsilk fff8dc fff8dc eee8cd cdc8b1 8b8878
ivory fffff0 fffff0 eeeee0 cdcdc1 8b8b83 lemonchiffon fffacd fffacd eee9bf cdc9a5 8b8970 seashell fff5ee
fff5ee eee5de cdc5bf 8b8682 honeydew f0fff0 f0fff0 e0eee0 c1cdc1 838b83 mintcream f5fffa azure f0ffff f0ffff
e0eeee c1cdcd 838b8b aliceblue f0f8ff lavender e6e6fa lavenderblush fff0f5 fff0f5 eee0e5 cdc1c5 8b8386
mistyrose ffe4e1 ffe4e1 eed5d2 cdb7b5 8b7d7b white ffffff black 000000 darkslategray 2f4f4f 97ffff 8deeee
79cdcd 528b8b dimgray 696969 slategray 708090 c6e2ff b9d3ee 9fb6cd 6c7b8b lightslategray 778899 gray bebebe
030303 050505 080808 0a0a0a x11gray bebebe webgray 808080 lightgray d3d3d3 midnightblue 191970 navy 000080
navyblue 000080 cornflowerblue 6495ed darkslateblue 483d8b slateblue 6a5acd 836fff 7a67ee 6959cd 473c8b
mediumslateblue 7b68ee lightslateblue 8470ff mediumblue 0000cd royalblue 4169e1 4876ff 436eee 3a5fcd 27408b
blue 0000ff 0000ff 0000ee 0000cd 00008b dodgerblue 1e90ff 1e90ff 1c86ee 1874cd 104e8b deepskyblue 00bfff
00bfff 00b2ee 009acd 00688b skyblue 87ceeb 87ceff 7ec0ee 6ca6cd 4a708b lightskyblue 87cefa b0e2ff a4d3ee
8db6cd 607b8b steelblue 4682b4 63b8ff 5cacee 4f94cd 36648b lightsteelblue b0c4de cae1ff bcd2ee a2b5cd 6e7b8b
lightblue add8e6 bfefff b2dfee 9ac0cd 68838b powderblue b0e0e6 paleturquoise afeeee bbffff aeeeee 96cdcd
668b8b darkturquoise 00ced1 mediumturquoise 48d1cc turquoise 40e0d0 00f5ff 00e5ee 00c5cd 00868b cyan 00ffff
00ffff 00eeee 00cdcd 008b8b aqua 00ffff lightcyan e0ffff e0ffff d1eeee b4cdcd 7a8b8b cadetblue 5f9ea0 98f5ff
8ee5ee 7ac5cd 53868b mediumaquamarine 66cdaa aquamarine 7fffd4 7fffd4 76eec6 66cdaa 458b74 darkgreen 006400
darkolivegreen 556b2f caff70 bcee68 a2cd5a 6e8b3d darkseagreen 8fbc8f c1ffc1 b4eeb4 9bcd9b 698b69 seagreen
2e8b57 54ff9f 4eee94 43cd80 2e8b57 mediumseagreen 3cb371 lightseagreen 20b2aa palegreen 98fb98 9aff9a 90ee90
7ccd7c 548b54 springgreen 00ff7f 00ff7f 00ee76 00cd66 008b45 lawngreen 7cfc00 green 00ff00 00ff00 00ee00
00cd00 008b00 lime 00ff00 x11green 00ff00 webgreen 008000 chartreuse 7fff00 7fff00 76ee00 66cd00 458b00
mediumspringgreen 00fa9a greenyellow adff2f limegreen 32cd32 yellowgreen 9acd32 forestgreen 228b22 olivedrab
6b8e23 c0ff3e b3ee3a 9acd32 698b22 darkkhaki bdb76b khaki f0e68c fff68f eee685 cdc673 8b864e palegoldenrod
eee8aa lightgoldenrodyellow fafad2 lightyellow ffffe0 ffffe0 eeeed1 cdcdb4 8b8b7a yellow ffff00 ffff00 eeee00
cdcd00 8b8b00 gold ffd700 ffd700 eec900 cdad00 8b7500 lightgoldenrod eedd82 ffec8b eedc82 cdbe70 8b814c
goldenrod daa520 ffc125 eeb422 cd9b1d 8b6914 darkgoldenrod b8860b ffb90f eead0e cd950c 8b6508 rosybrown bc8f8f
ffc1c1 eeb4b4 cd9b9b 8b6969 indianred cd5c5c ff6a6a ee6363 cd5555 8b3a3a saddlebrown 8b4513 sienna a0522d
ff8247 ee7942 cd6839 8b4726 peru cd853f burlywood deb887 ffd39b eec591 cdaa7d 8b7355 beige f5f5dc wheat f5deb3
ffe7ba eed8ae cdba96 8b7e66 sandybrown f4a460 tan d2b48c ffa54f ee9a49 cd853f 8b5a2b chocolate d2691e ff7f24
ee7621 cd661d 8b4513 firebrick b22222 ff3030 ee2c2c cd2626 8b1a1a brown a52a2a ff4040 ee3b3b cd3333 8b2323
darksalmon e9967a salmon fa8072 ff8c69 ee8262 cd7054 8b4c39 lightsalmon ffa07a ffa07a ee9572 cd8162 8b5742
orange ffa500 ffa500 ee9a00 cd8500 8b5a00 darkorange ff8c00 ff7f00 ee7600 cd6600 8b4500 coral ff7f50 ff7256
ee6a50 cd5b45 8b3e2f lightcoral f08080 tomato ff6347 ff6347 ee5c42 cd4f39 8b3626 orangered ff4500 ff4500
ee4000 cd3700 8b2500 red ff0000 ff0000 ee0000 cd0000 8b0000 hotpink ff69b4 ff6eb4 ee6aa7 cd6090 8b3a62
deeppink ff1493 ff1493 ee1289 cd1076 8b0a50 pink ffc0cb ffb5c5 eea9b8 cd919e 8b636c lightpink ffb6c1 ffaeb9
eea2ad cd8c95 8b5f65 palevioletred db7093 ff82ab ee799f cd6889 8b475d maroon b03060 ff34b3 ee30a7 cd2990
8b1c62 x11maroon b03060 webmaroon 800000 mediumvioletred c71585 violetred d02090 ff3e96 ee3a8c cd3278 8b2252
magenta ff00ff ff00ff ee00ee cd00cd 8b008b fuchsia ff00ff violet ee82ee plum dda0dd ffbbff eeaeee cd96cd
8b668b orchid da70d6 ff83fa ee7ae9 cd69c9 8b4789 mediumorchid ba55d3 e066ff d15fee b452cd 7a378b darkorchid
9932cc bf3eff b23aee 9a32cd 68228b darkviolet 9400d3 blueviolet 8a2be2 purple a020f0 9b30ff 912cee 7d26cd
551a8b x11purple a020f0 webpurple 800080 mediumpurple 9370db ab82ff 9f79ee 8968cd 5d478b thistle d8bfd8 ffe1ff
eed2ee cdb5cd 8b7b8b darkgray a9a9a9 darkblue 00008b darkcyan 008b8b darkmagenta 8b008b darkred 8b0000
lightgreen 90ee90 crimson dc143c indigo 4b0082 olive 808000 rebeccapurple 663399 silver c0c0c0 teal 008080";
