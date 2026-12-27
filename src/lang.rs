//! Words on screen in English and Arabic. The language follows Windows.

use std::sync::atomic::{AtomicBool, Ordering};

static ARABIC: AtomicBool = AtomicBool::new(false);

/// Follows the display language of Windows, unless `lang = en` or `lang = ar` is set.
pub fn init(choice: Option<&str>) {
    let ar = match choice {
        Some("ar") => true,
        Some("en") => false,
        // The low ten bits are the language, 1 is Arabic in every country.
        _ => unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3FF == 1 },
    };
    ARABIC.store(ar, Ordering::Relaxed);
}

/// Arabic also means that the layout runs from right to left.
pub fn arabic() -> bool {
    ARABIC.load(Ordering::Relaxed)
}

/// The Arabic for an English text, whatever the current language is.
pub fn in_arabic(s: &str) -> Option<&'static str> {
    WORDS.iter().find(|w| w.0 == s).map(|w| w.1)
}

pub fn tr(s: &'static str) -> &'static str {
    if arabic() { in_arabic(s).unwrap_or(s) } else { s }
}

/// Like `tr`, with every `{}` replaced in order.
pub fn trf(s: &'static str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut a = args.iter();
    for (i, p) in tr(s).split("{}").enumerate() {
        if i > 0 {
            out.push_str(a.next().unwrap_or(&""));
        }
        out.push_str(p);
    }
    out
}

const WORDS: &[(&str, &str)] = &[
    // Settings page
    ("Settings", "الإعدادات"),
    ("Theme", "المظهر"),
    ("Transparency is off", "الشفافية متوقفة"),
    ("Black", "أسود"),
    ("Glass", "زجاج"),
    ("Liquid", "سائل"),
    ("Start with Windows", "التشغيل مع ويندوز"),
    ("Tuck away over maximized windows", "الانكماش فوق النوافذ المكبّرة"),
    ("Open on hover", "الفتح عند مرور المؤشر"),
    ("Announce new songs", "إظهار الأغنية الجديدة"),
    ("Show volume changes", "إظهار تغيّر مستوى الصوت"),
    ("Live sound bars", "أشرطة صوت حيّة"),
    ("Synced lyrics from lrclib.net", "كلمات متزامنة من lrclib.net"),
    ("Show apps using the microphone", "إظهار التطبيقات التي تستخدم الميكروفون"),
    ("Discord", "ديسكورد"),
    ("Connect", "ربط"),
    ("Not running", "غير مفتوح"),
    ("Waiting for you", "بانتظارك"),
    ("Connected", "متصل"),
    ("Needs attention", "يحتاج إلى انتباهك"),
    ("Weather", "الطقس"),
    ("Choose a city", "اختر مدينة"),
    ("Updates", "التحديثات"),
    ("Check now", "تحقق الآن"),
    ("Checking", "جارٍ التحقق"),
    ("Up to date", "لديك أحدث إصدار"),
    ("Get {}", "تنزيل {}"),
    ("Could not check", "تعذّر التحقق"),
    ("Rebuild file index", "إعادة بناء فهرس الملفات"),
    ("Working", "جارٍ العمل"),
    ("Run", "تشغيل"),
    ("{} to search", "{} للبحث"),
    ("the tray icon", "أيقونة شريط المهام"),
    ("Quit", "إنهاء"),
    ("Open", "فتح"),
    ("Quit Winland", "إنهاء Winland"),
    // Discord page
    ("Discord is connected", "ديسكورد متصل"),
    ("Join a voice channel and it shows up here.", "ادخل قناة صوتية وستظهر هنا."),
    ("Disconnect", "إلغاء الربط"),
    ("Discord only lets you control voice from an app you own,", "يسمح ديسكورد بالتحكم بالصوت من تطبيق تملكه أنت فقط،"),
    ("so this uses a free one of yours. It takes a minute.", "لذلك نستخدم تطبيقًا مجانيًا باسمك. يستغرق ذلك دقيقة."),
    ("Create an application on the developer page", "أنشئ تطبيقًا في صفحة المطورين"),
    ("Under OAuth2, add the redirect  http://localhost  and save", "في OAuth2 أضف الرابط  http://localhost  ثم احفظ"),
    ("Copy its Client ID and Client Secret into the boxes below", "انسخ Client ID و Client Secret إلى الخانتين أدناه"),
    ("Client Secret (saved)", "Client Secret (محفوظ)"),
    ("Press Authorize in the Discord window", "اضغط Authorize في نافذة ديسكورد"),
    ("Start Discord, then this connects", "افتح ديسكورد وسيتم الربط"),
    ("Open developer page", "فتح صفحة المطورين"),
    ("Paste the application ID first", "الصق Client ID أولًا"),
    ("Paste the client secret too", "الصق Client Secret أيضًا"),
    // Panel
    ("Live", "مباشر"),
    ("Paused", "متوقف مؤقتًا"),
    ("CPU", "المعالج"),
    ("RAM", "الذاكرة"),
    ("AC", "شحن"),
    ("BAT", "البطارية"),
    ("{} is talking", "المتحدث الآن: {}"),
    ("Just you \u{b7} {}", "أنت فقط \u{b7} {}"),
    ("{} people \u{b7} {}", "الموجودون: {} \u{b7} {}"),
    ("Using your mic \u{b7} {}", "يستخدم الميكروفون \u{b7} {}"),
    ("Unmute mic", "تشغيل الميكروفون"),
    ("Mute mic", "كتم الميكروفون"),
    ("Unmute", "تشغيل الصوت"),
    ("Mute", "كتم الصوت"),
    ("5 min timer", "مؤقت 5 دقائق"),
    ("Keep awake", "منع السكون"),
    ("Search", "بحث"),
    ("Drop to keep on the shelf", "أفلت الملفات لحفظها على الرف"),
    // Notes
    ("Time\u{2019}s up", "انتهى الوقت"),
    ("Microphone muted", "الميكروفون مكتوم"),
    ("Microphone on", "الميكروفون يعمل"),
    ("No microphone found", "لا يوجد ميكروفون"),
    ("{} turned the camera on", "الكاميرا يستخدمها {}"),
    ("1 file on the shelf", "ملف واحد على الرف"),
    ("{} files on the shelf", "الملفات على الرف: {}"),
    ("Charging, {}%", "يشحن الآن، {}%"),
    ("On battery, {}%", "على البطارية، {}%"),
    ("Battery low, {}%", "البطارية منخفضة، {}%"),
    ("Copied", "تم النسخ"),
    ("{} copied", "تم نسخ {}"),
    ("Timer set for {}", "ضُبط المؤقت على {}"),
    ("Keeping the PC awake", "الجهاز لن يدخل في السكون"),
    ("Normal sleep", "عاد السكون المعتاد"),
    ("Quiet mode is off", "انتهى وضع الهدوء"),
    ("Quiet for an hour", "هدوء لمدة ساعة"),
    ("Quiet for {} minutes", "هدوء، بالدقائق: {}"),
    ("Weather is off", "أُوقف الطقس"),
    ("Could not find that place", "لم نجد هذا المكان"),
    ("Weather for {}", "الطقس في {}"),
    ("{} is taken. Search is on {}", "الاختصار {} مستخدم. البحث على {}"),
    // Search
    ("Search apps, files, settings, or calculate", "ابحث عن تطبيقات وملفات وإعدادات، أو احسب"),
    ("Reading your drives for the first time. Files appear when this is done.", "نقرأ أقراصك لأول مرة. ستظهر الملفات عند الانتهاء."),
    ("Try \u{201c}timer 10 min\u{201d}, \u{201c}*.pdf invoice\u{201d} or \u{201c}15% of 240\u{201d}", "جرّب «مؤقت 10 دقائق» أو «طقس الرياض» أو «\u{200e}240 * 15%\u{200e}»"),
    ("Press Enter again: {}", "اضغط Enter مرة أخرى: {}"),
    ("Enter open   \u{b7}   Ctrl+Enter show in folder   \u{b7}   Ctrl+C copy path", "Enter فتح   \u{b7}   Ctrl+Enter إظهار في المجلد   \u{b7}   Ctrl+C نسخ المسار"),
    ("Enter open   \u{b7}   Ctrl+Shift+Enter run as administrator", "Enter فتح   \u{b7}   Ctrl+Shift+Enter تشغيل كمسؤول"),
    ("Enter switch to window", "Enter الانتقال إلى النافذة"),
    ("Enter copy result", "Enter نسخ الناتج"),
    ("Enter run   \u{b7}   Esc close", "Enter تنفيذ   \u{b7}   Esc إغلاق"),
    ("Indexing files", "جارٍ فهرسة الملفات"),
    ("App", "تطبيق"),
    ("Open window", "نافذة مفتوحة"),
    ("Command", "أمر"),
    ("Timer", "مؤقت"),
    ("Browser", "المتصفح"),
    ("Press Enter to copy", "اضغط Enter للنسخ"),
    ("From open-meteo.com", "من open-meteo.com"),
    ("Start a {} timer", "تشغيل مؤقت {}"),
    ("{} min", "{} دقيقة"),
    ("Weather: type a city after it", "الطقس: اكتب اسم المدينة بعدها"),
    ("Turn weather off", "إيقاف الطقس"),
    ("Show the weather for {}", "عرض الطقس في {}"),
    ("Search the web for \u{201c}{}\u{201d}", "البحث في الويب عن «{}»"),
    // Commands
    ("Lock", "قفل الجهاز"),
    ("Sleep", "سكون"),
    ("Restart", "إعادة التشغيل"),
    ("Shut down", "إيقاف التشغيل"),
    ("Sign out", "تسجيل الخروج"),
    ("Empty Recycle Bin", "إفراغ سلة المحذوفات"),
    ("Mute microphone", "كتم الميكروفون"),
    ("Mute sound", "كتم الصوت"),
    ("Quiet mode", "وضع الهدوء"),
    ("Winland settings", "إعدادات Winland"),
    // Pages of Windows Settings
    ("Display", "الشاشة"),
    ("Night light", "الإضاءة الليلية"),
    ("Sound", "الصوت"),
    ("Volume mixer", "خالط الصوت"),
    ("Notifications", "الإشعارات"),
    ("Power and battery", "الطاقة والبطارية"),
    ("Storage", "التخزين"),
    ("Multitasking", "تعدد المهام"),
    ("Clipboard", "الحافظة"),
    ("Remote Desktop", "سطح المكتب البعيد"),
    ("About this PC", "حول هذا الكمبيوتر"),
    ("Bluetooth", "البلوتوث"),
    ("Printers and scanners", "الطابعات والماسحات الضوئية"),
    ("Mouse", "الماوس"),
    ("Touchpad", "لوحة اللمس"),
    ("Keyboard typing", "الكتابة ولوحة المفاتيح"),
    ("Wi-Fi", "واي فاي"),
    ("Network status", "حالة الشبكة"),
    ("VPN", "الشبكة الافتراضية VPN"),
    ("Mobile hotspot", "نقطة الاتصال المحمولة"),
    ("Airplane mode", "وضع الطائرة"),
    ("Proxy", "الوكيل"),
    ("Wallpaper", "خلفية الشاشة"),
    ("Colors", "الألوان"),
    ("Themes", "السمات"),
    ("Lock screen", "شاشة القفل"),
    ("Taskbar", "شريط المهام"),
    ("Start menu", "قائمة ابدأ"),
    ("Fonts", "الخطوط"),
    ("Installed apps", "التطبيقات المثبتة"),
    ("Default apps", "التطبيقات الافتراضية"),
    ("Startup apps", "تطبيقات بدء التشغيل"),
    ("Accounts", "الحسابات"),
    ("Sign-in options", "خيارات تسجيل الدخول"),
    ("Date and time", "التاريخ والوقت"),
    ("Language and region", "اللغة والمنطقة"),
    ("Game Mode", "وضع اللعب"),
    ("Game Bar", "شريط الألعاب"),
    ("Text size", "حجم النص"),
    ("Mouse pointer size", "حجم مؤشر الماوس"),
    ("Windows Security", "أمان ويندوز"),
    ("Microphone privacy", "خصوصية الميكروفون"),
    ("Camera privacy", "خصوصية الكاميرا"),
    ("Location privacy", "خصوصية الموقع"),
    ("Windows Update", "تحديث ويندوز"),
    ("Recovery", "الاسترداد"),
    ("Troubleshoot", "استكشاف الأخطاء"),
    ("For developers", "للمطورين"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_complete() {
        for (i, (en, ar)) in WORDS.iter().enumerate() {
            assert_eq!(en.matches("{}").count(), ar.matches("{}").count(), "{en}");
            assert!(!WORDS[..i].iter().any(|w| w.0 == *en), "twice: {en}");
        }
        for s in crate::search::titles().chain(crate::view::labels()) {
            assert!(in_arabic(s).is_some(), "not translated: {s}");
        }
    }
}
