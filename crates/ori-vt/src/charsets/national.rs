// Written by a script. Not to be edited by hand.

use super::Set;

/// DEC's national replacement sets: they need mode 42.
pub(super) const NATIONAL: [Set; 16] = [
    Set { ident: 0x0034, base: 0, text: "\x01#£\x01@¾\x01[ĳ½|\x01{¨ƒ¼´" },
    Set { ident: 0x0043, base: 0, text: "\x01[ÄÖÅÜ\x01`é\x01{äöåü" },
    Set { ident: 0x0052, base: 3, text: "\x01@à\x01[°ç§\x01{éùè¨" },
    Set { ident: 0x0051, base: 5, text: "\x01#\x04=#\x01[â\x01]êî\x01`ô\x01~û" },
    Set { ident: 0x004b, base: 4, text: "\x01@§\x01]Ü\x04=^\x01}üß" },
    Set { ident: 0x0059, base: 5, text: "\x01@§\x01]é\x01`ù\x01{àò\x01~ì" },
    Set { ident: 0x0045, base: 4, text: "\x01@Ä\x01[ÆØ\x01`ä\x01{æø" },
    Set { ident: 0x02b6, base: 0, text: "\x01[ÃÇÕ\x01{ãçõ" },
    Set { ident: 0x005a, base: 8, text: "\x01[¡Ñ¿\x01`\x04;`°ñç~" },
    Set { ident: 0x0048, base: 4, text: "\x01@É" },
    Set { ident: 0x003d, base: 6, text: "\x01#ù\x01[é\x01_è\x01{äöü" },
    Set { ident: 0x013e, base: 0, text: "\x01a\x04-ΑΧ\x04#Ο\x04$ΣΞΨΩ\x02\x02" },
    Set { ident: 0x02bd, base: 0, text: "\x01`\x04;א" },
    Set { ident: 0x0335, base: 0, text: "\x01`ЮАБЦДЕФГХ\x04(ИЯ\x04$РЖВЬЫЗШЭЩЧ" },
    Set { ident: 0x02b2, base: 4, text: "\x01&ğ\x01@İ\x01[Ş\x01]Ç\x01`Ğ\x01{ş\x01}ç" },
    Set { ident: 0x02b3, base: 0, text: "\x01@Ž\x01[ŠĐĆČ\x01`ž\x01{šđćč" },
];

/// Finals that mean the same as another: DEC gave some sets two or three, and the second ROM of the
/// VT100 held the usual characters.
pub(super) const SAME: [(u8, u8); 8] = [(b'5', b'C'), (b'f', b'R'), (b'9', b'Q'), (b'`', b'E'), (b'6', b'E'), (b'7', b'H'), (b'1', b'B'), (b'2', b'0')];
