//! The tweaks themselves. A comment names the source of each group.
//!
//! The selection was inspired by WinUtil by Chris Titus Tech (MIT license), but every entry was
//! checked against the documentation of Microsoft.

use super::{Action, Section, Start, Tweak};

pub const CATALOG: &[Tweak] = &[
    // There is a documented policy, AllowNewsAndInterests, but Windows refuses it to programs like
    // this one [observed on build 26300]. Removing the app is what Windows users report to work.
    // https://learn.microsoft.com/en-us/answers/questions/4061578/which-method-should-i-use-to-uninstall-widgets
    Tweak {
        id: "widgets",
        section: Section::Distractions,
        name: (
            "Nachrichten und Widgets links in der Taskleiste entfernen",
            "Remove news and widgets on the left of the taskbar",
        ),
        effect: (
            "Das Wetter und die Schlagzeilen verschwinden. Im Microsoft Store heißt die App „Windows Web Experience Pack“.",
            "The weather and the headlines disappear. In the Microsoft Store, the app is called \"Windows Web Experience Pack\".",
        ),
        recommended: true,
        action: Action::RemoveApp("MicrosoftWindows.Client.WebExperience"),
    },
    // https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-search
    Tweak {
        id: "highlights",
        section: Section::Distractions,
        name: (
            "Bunte Bilder und Tipps im Suchfeld ausblenden",
            "Hide pictures and tips in the search box",
        ),
        effect: (
            "Die Suche selbst funktioniert wie bisher.",
            "The search itself works as before.",
        ),
        recommended: true,
        action: Action::Policy(&[(
            r"SOFTWARE\Policies\Microsoft\Windows\Windows Search",
            "EnableDynamicContentInWSB",
            0,
        )]),
    },
    // https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-start
    Tweak {
        id: "start-sites",
        section: Section::Distractions,
        name: (
            "Webseiten-Vorschläge im Startmenü ausblenden",
            "Hide suggested websites in the start menu",
        ),
        effect: (
            "Deine Programme im Startmenü bleiben.",
            "Your programs in the start menu stay.",
        ),
        recommended: true,
        action: Action::Policy(&[(
            r"SOFTWARE\Policies\Microsoft\Windows\Explorer",
            "HideRecommendedPersonalizedSites",
            1,
        )]),
    },
    Tweak {
        id: "start-recommended",
        section: Section::Distractions,
        name: (
            "Bereich „Empfohlen“ im Startmenü ausblenden",
            "Hide the \"Recommended\" section of the start menu",
        ),
        effect: (
            "Zuletzt benutzte Dateien stehen dann nicht mehr im Startmenü.",
            "Recently used files are then no longer in the start menu.",
        ),
        recommended: false,
        action: Action::Policy(&[(
            r"SOFTWARE\Policies\Microsoft\Windows\Explorer",
            "HideRecommendedSection",
            1,
        )]),
    },
    // https://learn.microsoft.com/en-us/windows/privacy/manage-connections-from-windows-operating-system-components-to-microsoft-services
    Tweak {
        id: "feedback",
        section: Section::Distractions,
        name: (
            "Windows fragt nicht mehr nach deiner Meinung",
            "Windows no longer asks for your opinion",
        ),
        effect: (
            "Umfragen von Microsoft erscheinen nicht mehr.",
            "Surveys by Microsoft no longer appear.",
        ),
        recommended: true,
        action: Action::Policy(&[(
            r"SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            "DoNotShowFeedbackNotifications",
            1,
        )]),
    },
    // https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-privacy
    Tweak {
        id: "advertising",
        section: Section::Privacy,
        name: ("Werbe-Kennung abschalten", "Turn off the advertising ID"),
        effect: (
            "Apps können Werbung nicht mehr auf dich zuschneiden.",
            "Apps can no longer tailor ads to you.",
        ),
        recommended: true,
        action: Action::Policy(&[(
            r"SOFTWARE\Policies\Microsoft\Windows\AdvertisingInfo",
            "DisabledByGroupPolicy",
            1,
        )]),
    },
    Tweak {
        id: "activity",
        section: Section::Privacy,
        name: (
            "Aktivitätsverlauf abschalten",
            "Turn off the activity history",
        ),
        effect: (
            "Windows sammelt und verschickt nicht mehr, was du geöffnet hast.",
            "Windows no longer collects and sends what you have opened.",
        ),
        recommended: true,
        action: Action::Policy(&[
            (
                r"SOFTWARE\Policies\Microsoft\Windows\System",
                "EnableActivityFeed",
                0,
            ),
            (
                r"SOFTWARE\Policies\Microsoft\Windows\System",
                "PublishUserActivities",
                0,
            ),
            (
                r"SOFTWARE\Policies\Microsoft\Windows\System",
                "UploadUserActivities",
                0,
            ),
        ]),
    },
    // https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-deliveryoptimization
    Tweak {
        id: "delivery",
        section: Section::Privacy,
        name: (
            "Updates nicht an fremde Computer verteilen",
            "Do not share updates with other computers",
        ),
        effect: (
            "Dein Internet wird nicht mehr zum Verteilen benutzt. Eigene Updates kommen weiter.",
            "Your connection is no longer used for sharing. Your own updates still arrive.",
        ),
        recommended: true,
        action: Action::Policy(&[(
            r"SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization",
            "DODownloadMode",
            0,
        )]),
    },
    // https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-windowsai
    Tweak {
        id: "recall",
        section: Section::Privacy,
        name: (
            "Recall: keine Bildschirmfotos speichern",
            "Recall: save no pictures of the screen",
        ),
        effect: (
            "Betrifft nur neuere Computer mit KI-Chip. Bereits gespeicherte Recall-Bilder löscht Windows dabei.",
            "Only matters for newer computers with an AI chip. Windows deletes Recall pictures that are already saved.",
        ),
        recommended: false,
        action: Action::Policy(&[(
            r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
            "DisableAIDataAnalysis",
            1,
        )]),
    },
    // https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-systemparametersinfow; the numbers are observed
    Tweak {
        id: "pointer",
        section: Section::Gaming,
        name: (
            "Mausbeschleunigung ausschalten",
            "Turn off mouse acceleration",
        ),
        effect: (
            "Gleiche Handbewegung, gleicher Weg. Gut zum Zielen, anfangs ungewohnt.",
            "Same movement of the hand, same distance. Good for aiming, unfamiliar at first.",
        ),
        recommended: false,
        action: Action::EvenPointer,
    },
    // https://learn.microsoft.com/en-us/windows/win32/power/power-policy-settings
    Tweak {
        id: "performance",
        section: Section::Gaming,
        name: (
            "Energieplan „Höchstleistung“",
            "\"High performance\" power plan",
        ),
        effect: (
            "Der Prozessor taktet seltener herunter. Braucht mehr Strom, für Laptops nicht geeignet.",
            "The processor slows down less often. Needs more power, not suited for laptops.",
        ),
        recommended: false,
        action: Action::HighPerformance,
    },
    // https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-applicationmanagement
    Tweak {
        id: "recording",
        section: Section::Gaming,
        name: (
            "Spielaufnahme von Windows abschalten",
            "Turn off game recording by Windows",
        ),
        effect: (
            "Aufnahmen und Clips mit der Xbox Game Bar gehen dann nicht mehr.",
            "Recordings and clips with the Xbox Game Bar then no longer work.",
        ),
        recommended: false,
        action: Action::Policy(&[(
            r"SOFTWARE\Policies\Microsoft\Windows\GameDVR",
            "AllowGameDVR",
            0,
        )]),
    },
    // https://learn.microsoft.com/en-us/windows/iot/iot-enterprise/optimize/services
    Tweak {
        id: "service-telemetry",
        section: Section::Services,
        name: ("Telemetrie abschalten", "Turn off telemetry"),
        effect: (
            "Sammelt Nutzungsdaten und schickt sie an Microsoft.",
            "Collects usage data and sends it to Microsoft.",
        ),
        recommended: true,
        action: Action::Service("DiagTrack", Start::Automatic),
    },
    Tweak {
        id: "service-demo",
        section: Section::Services,
        name: (
            "Vorführmodus für Geschäfte abschalten",
            "Turn off demo mode for shops",
        ),
        effect: (
            "Wird nur auf Ausstellungsgeräten gebraucht.",
            "Only needed on display devices.",
        ),
        recommended: true,
        action: Action::Service("RetailDemo", Start::Manual),
    },
    Tweak {
        id: "service-maps",
        section: Section::Services,
        name: ("Offline-Karten abschalten", "Turn off offline maps"),
        effect: (
            "Aktualisiert heruntergeladene Karten. Karten im Browser gehen weiter.",
            "Updates downloaded maps. Maps in the browser still work.",
        ),
        recommended: true,
        action: Action::Service("MapsBroker", Start::Automatic),
    },
    Tweak {
        id: "service-fax",
        section: Section::Services,
        name: ("Fax abschalten", "Turn off fax"),
        effect: (
            "Wird nur gebraucht, wenn du mit diesem Computer faxt.",
            "Only needed if you send faxes with this computer.",
        ),
        recommended: true,
        action: Action::Service("Fax", Start::Manual),
    },
    Tweak {
        id: "service-media",
        section: Section::Services,
        name: (
            "Netzwerkfreigabe des alten Media Players abschalten",
            "Turn off sharing by the old media player",
        ),
        effect: (
            "Gibt Musik und Filme an andere Geräte frei.",
            "Shares music and films with other devices.",
        ),
        recommended: true,
        action: Action::Service("WMPNetworkSvc", Start::Manual),
    },
    Tweak {
        id: "service-wallet",
        section: Section::Services,
        name: (
            "Windows-Brieftasche abschalten",
            "Turn off the Windows wallet",
        ),
        effect: (
            "Veralteter Dienst für digitale Karten. Bezahlen im Browser geht weiter.",
            "Outdated service for digital cards. Paying in the browser still works.",
        ),
        recommended: true,
        action: Action::Service("WalletService", Start::Manual),
    },
    Tweak {
        id: "service-nfc",
        section: Section::Services,
        name: ("Bezahlen per NFC abschalten", "Turn off payments by NFC"),
        effect: (
            "Nur nötig, wenn du den Computer an ein Bezahlterminal hältst.",
            "Only needed if you hold the computer to a payment terminal.",
        ),
        recommended: false,
        action: Action::Service("SEMgrSvc", Start::Manual),
    },
    Tweak {
        id: "service-location",
        section: Section::Services,
        name: ("Standort abschalten", "Turn off location"),
        effect: (
            "Wetter, Karten und „Mein Gerät suchen“ kennen deinen Ort dann nicht mehr.",
            "Weather, maps and \"Find my device\" then no longer know where you are.",
        ),
        recommended: false,
        action: Action::Service("lfsvc", Start::Manual),
    },
    Tweak {
        id: "service-links",
        section: Section::Services,
        name: (
            "Verfolgung von Verknüpfungen abschalten",
            "Turn off link tracking",
        ),
        effect: (
            "Verknüpfungen finden verschobene Dateien dann eventuell nicht mehr.",
            "Shortcuts may then no longer find files that were moved.",
        ),
        recommended: false,
        action: Action::Service("TrkWks", Start::Automatic),
    },
    Tweak {
        id: "service-insider",
        section: Section::Services,
        name: (
            "Windows-Insider-Programm abschalten",
            "Turn off the Windows Insider Program",
        ),
        effect: (
            "Nicht abschalten, wenn du Vorabversionen von Windows bekommst.",
            "Do not turn it off if you receive previews of Windows.",
        ),
        recommended: false,
        action: Action::Service("wisvc", Start::Manual),
    },
    // https://learn.microsoft.com/en-us/uwp/api/windows.management.deployment.packagemanager.removepackageasync
    Tweak {
        id: "app-news",
        section: Section::Apps,
        name: ("Nachrichten", "News"),
        effect: ("Schlagzeilen von Microsoft.", "Headlines by Microsoft."),
        recommended: true,
        action: Action::RemoveApp("Microsoft.BingNews"),
    },
    Tweak {
        id: "app-start-experiences",
        section: Section::Apps,
        name: ("Start Experiences", "Start Experiences"),
        effect: (
            "Liefert die Nachrichten für die Widgets.",
            "Provides the news for the widgets.",
        ),
        recommended: true,
        action: Action::RemoveApp("Microsoft.StartExperiencesApp"),
    },
    Tweak {
        id: "app-bing",
        section: Section::Apps,
        name: ("Bing-Suche", "Bing Search"),
        effect: (
            "Websuche im Startmenü. Der Browser ist nicht betroffen.",
            "Web search in the start menu. The browser is not affected.",
        ),
        recommended: true,
        action: Action::RemoveApp("Microsoft.BingSearch"),
    },
    Tweak {
        id: "app-feedback-hub",
        section: Section::Apps,
        name: ("Feedback-Hub", "Feedback Hub"),
        effect: (
            "Meldet Fehler an Microsoft.",
            "Reports problems to Microsoft.",
        ),
        recommended: true,
        action: Action::RemoveApp("Microsoft.WindowsFeedbackHub"),
    },
    Tweak {
        id: "app-office-hub",
        section: Section::Apps,
        name: ("Microsoft 365 (Startseite)", "Microsoft 365 (hub)"),
        effect: (
            "Nur die Startseite. Word und Excel bleiben.",
            "Only the hub. Word and Excel stay.",
        ),
        recommended: true,
        action: Action::RemoveApp("Microsoft.MicrosoftOfficeHub"),
    },
    Tweak {
        id: "app-power-automate",
        section: Section::Apps,
        name: ("Power Automate", "Power Automate"),
        effect: (
            "Automatisiert Abläufe. Eigene Abläufe laufen dann nicht mehr.",
            "Automates tasks. Your own flows then no longer run.",
        ),
        recommended: true,
        action: Action::RemoveApp("Microsoft.PowerAutomateDesktop"),
    },
    Tweak {
        id: "app-dev-home",
        section: Section::Apps,
        name: ("Dev Home", "Dev Home"),
        effect: ("Für Entwickler.", "For developers."),
        recommended: true,
        action: Action::RemoveApp("Microsoft.Windows.DevHome"),
    },
    Tweak {
        id: "app-get-started",
        section: Section::Apps,
        name: ("Tipps", "Tips"),
        effect: ("Einführung in Windows.", "Introduction to Windows."),
        recommended: true,
        action: Action::RemoveApp("Microsoft.Getstarted"),
    },
    Tweak {
        id: "app-copilot",
        section: Section::Apps,
        name: ("Copilot", "Copilot"),
        effect: (
            "Der KI-Assistent von Microsoft.",
            "The AI assistant by Microsoft.",
        ),
        recommended: false,
        action: Action::RemoveApp("Microsoft.Copilot"),
    },
    Tweak {
        id: "app-solitaire",
        section: Section::Apps,
        name: ("Solitaire", "Solitaire"),
        effect: (
            "Kartenspiele mit Werbung. Spielstände gehen verloren.",
            "Card games with ads. Progress is lost.",
        ),
        recommended: false,
        action: Action::RemoveApp("Microsoft.MicrosoftSolitaireCollection"),
    },
    Tweak {
        id: "app-clipchamp",
        section: Section::Apps,
        name: ("Clipchamp", "Clipchamp"),
        effect: (
            "Videos schneiden. Eigene Projekte vorher sichern.",
            "Edits videos. Save your own projects first.",
        ),
        recommended: false,
        action: Action::RemoveApp("Clipchamp.Clipchamp"),
    },
    Tweak {
        id: "app-weather",
        section: Section::Apps,
        name: ("Wetter", "Weather"),
        effect: ("Die Wetter-App.", "The weather app."),
        recommended: false,
        action: Action::RemoveApp("Microsoft.BingWeather"),
    },
    Tweak {
        id: "app-todo",
        section: Section::Apps,
        name: ("To Do", "To Do"),
        effect: ("Aufgabenlisten.", "Task lists."),
        recommended: false,
        action: Action::RemoveApp("Microsoft.Todos"),
    },
    Tweak {
        id: "app-get-help",
        section: Section::Apps,
        name: ("Hilfe", "Get Help"),
        effect: (
            "Hilfe und Problembehandlung von Microsoft.",
            "Help and troubleshooting by Microsoft.",
        ),
        recommended: false,
        action: Action::RemoveApp("Microsoft.GetHelp"),
    },
    Tweak {
        id: "app-phone-link",
        section: Section::Apps,
        name: ("Smartphone-Link", "Phone Link"),
        effect: (
            "Verbindet dein Handy mit dem Computer.",
            "Connects your phone with the computer.",
        ),
        recommended: false,
        action: Action::RemoveApp("Microsoft.YourPhone"),
    },
    Tweak {
        id: "app-teams",
        section: Section::Apps,
        name: ("Microsoft Teams", "Microsoft Teams"),
        effect: ("Videoanrufe und Chats.", "Video calls and chats."),
        recommended: false,
        action: Action::RemoveApp("MSTeams"),
    },
    Tweak {
        id: "app-outlook",
        section: Section::Apps,
        name: ("Outlook (neu)", "Outlook (new)"),
        effect: (
            "Achtung: Vielleicht liest du damit deine E-Mails.",
            "Careful: you may be reading your e-mail with it.",
        ),
        recommended: false,
        action: Action::RemoveApp("Microsoft.OutlookForWindows"),
    },
];
