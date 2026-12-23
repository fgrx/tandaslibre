#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    French,
    Spanish,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::English, Self::French, Self::Spanish];

    pub fn code(self) -> &'static str {
        self.tr("en", "fr", "es")
    }

    pub fn name(self) -> &'static str {
        self.tr("English", "Français", "Español")
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|language| language.code() == code)
    }

    pub fn tr(self, en: &'static str, fr: &'static str, es: &'static str) -> &'static str {
        match self {
            Self::English => en,
            Self::French => fr,
            Self::Spanish => es,
        }
    }

    pub fn track_processing_time(self) -> &'static str {
        self.tr(
            "Depending on your computer, processing can take several seconds to a few minutes per track.",
            "Selon la puissance de votre ordinateur, le traitement peut durer de plusieurs secondes à quelques minutes par morceau.",
            "Según tu equipo, el procesamiento puede tardar de varios segundos a unos minutos por tema.",
        )
    }

    pub fn settings(self) -> &'static str {
        self.tr("Settings", "Paramètres", "Configuración")
    }

    pub fn close(self) -> &'static str {
        self.tr("Close", "Fermer", "Cerrar")
    }

    pub fn cancel(self) -> &'static str {
        self.tr("Cancel", "Annuler", "Cancelar")
    }

    pub fn apply_to_toolkit(self) {
        use rune::labels::Label;
        rune::labels::set_locale(self.code());
        rune::labels::set_labels(move |label| {
            let translated = match label {
                Label::Cut => self.tr("Cut", "Couper", "Cortar"),
                Label::Copy => self.tr("Copy", "Copier", "Copiar"),
                Label::Paste => self.tr("Paste", "Coller", "Pegar"),
                Label::SelectAll => self.tr("Select All", "Tout sélectionner", "Seleccionar todo"),
                Label::Undo => self.tr("Undo", "Annuler", "Deshacer"),
                Label::Redo => self.tr("Redo", "Rétablir", "Rehacer"),
                Label::LearnSpelling => self.tr(
                    "Learn Spelling",
                    "Mémoriser l’orthographe",
                    "Aprender ortografía",
                ),
                Label::NoGuesses => self.tr(
                    "No Guesses Found",
                    "Aucune suggestion",
                    "No hay sugerencias",
                ),
                Label::Spellcheck => self.tr(
                    "Spellcheck",
                    "Vérification orthographique",
                    "Corrección ortográfica",
                ),
                Label::SpellcheckLanguages => self.tr(
                    "Spellcheck Languages",
                    "Langues de correction",
                    "Idiomas de corrección",
                ),
                Label::Menu("Edit") => self.tr("Edit", "Édition", "Edición"),
                Label::Menu("Window") => self.tr("Window", "Fenêtre", "Ventana"),
                Label::Minimize => self.tr("Minimize", "Réduire", "Minimizar"),
                Label::Maximize => self.tr("Maximize", "Agrandir", "Maximizar"),
                Label::Restore => self.tr("Restore", "Restaurer", "Restaurar"),
                Label::Zoom => self.tr("Zoom", "Zoom", "Zoom"),
                Label::BringAllToFront => self.tr(
                    "Bring All to Front",
                    "Tout ramener au premier plan",
                    "Traer todo al frente",
                ),
                Label::StartDictation => {
                    self.tr("Start Dictation", "Démarrer la dictée", "Iniciar dictado")
                }
                Label::EmojiAndSymbols => {
                    self.tr("Emoji & Symbols", "Emoji et symboles", "Emojis y símbolos")
                }
                Label::About(app) => {
                    return Some(format!(
                        "{} {app}",
                        self.tr("About", "À propos de", "Acerca de")
                    ))
                }
                Label::Services => self.tr("Services", "Services", "Servicios"),
                Label::Hide(app) => {
                    return Some(format!("{} {app}", self.tr("Hide", "Masquer", "Ocultar")))
                }
                Label::HideOthers => {
                    self.tr("Hide Others", "Masquer les autres", "Ocultar otras apps")
                }
                Label::ShowAll => self.tr("Show All", "Tout afficher", "Mostrar todo"),
                Label::Quit(app) => {
                    return Some(format!("{} {app}", self.tr("Quit", "Quitter", "Salir de")))
                }
                Label::Clear => self.tr("Clear", "Effacer", "Borrar"),
                Label::Close => self.close(),
                Label::Loading => self.tr("Loading", "Chargement", "Cargando"),
                Label::ContextMenu => self.tr("Context menu", "Menu contextuel", "Menú contextual"),
                _ => return None,
            };
            Some(translated.into())
        });
    }
}
