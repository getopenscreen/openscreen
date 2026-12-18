//! Progress is driven by actual worker events. Only the clock and spinner
//! advance locally. There is no estimate of provider completion time.
use crate::settings_store::FalProgress;
use std::time::Instant;

pub(crate) use openscreen_app::narration_generate::{Stage,Task,Update};

pub struct Progress {
    pub started: Instant,
    last_signal: Instant,
    pub stages: Vec<Stage>,
    task: Task,
    done: usize,
    total: usize,
    remote: Option<FalProgress>,
    pub cancelling: bool,
}

impl Progress {
    pub fn new(voice: bool, sync: bool) -> Self {
        let started = Instant::now();
        let mut stages = vec![Stage::Prepare];
        if voice {
            stages.push(Stage::Voice);
        }
        if sync {
            stages.push(Stage::Sync);
        }
        stages.push(Stage::Assemble);
        Self {
            started,
            last_signal: started,
            stages,
            task: Task::Check,
            done: 0,
            total: 0,
            remote: None,
            cancelling: false,
        }
    }

    pub fn update(&mut self, update: Update) -> bool {
        if self.cancelling {
            return false;
        }
        self.last_signal = Instant::now();
        match update {
            Update::Cancel => self.cancelling = true,
            Update::Task(task, done, total) => {
                self.task = task;
                self.done = done;
                self.total = total;
                self.remote = None;
            }
            Update::Remote(event) => {
                if self.remote == Some(event) {
                    return false;
                }
                self.remote = Some(event);
            }
        }
        true
    }

    pub fn stage(&self) -> Stage {
        self.task.stage()
    }

    pub fn title(&self, fr: bool) -> &'static str {
        if self.cancelling {
            return if fr {
                "Annulation en cours"
            } else {
                "Cancelling"
            };
        }
        let (f, e) = match self.task {
            Task::Check => ("Vérification des sources", "Checking sources"),
            Task::Clone => ("Préparation de la voix", "Preparing voice"),
            Task::Speech => ("Génération de la voix", "Generating speech"),
            Task::CachedVoice => ("Ajustement de la voix", "Fitting speech"),
            Task::Sync => ("Synchronisation labiale", "Syncing lips"),
            Task::Compose => ("Assemblage de la caméra", "Assembling camera"),
            Task::Apply => ("Mise à jour du montage", "Updating timeline"),
        };
        if fr {
            f
        } else {
            e
        }
    }

    pub fn count(&self, fr: bool) -> String {
        if self.cancelling || self.total <= 1 {
            return String::new();
        }
        let item = match (self.task, fr) {
            (Task::Compose, _) => "Clip",
            (_, true) => "Passage",
            (_, false) => "Segment",
        };
        format!("{item} {}/{}", self.done + 1, self.total)
    }

    pub fn detail(&self, fr: bool) -> String {
        use FalProgress::*;
        let tr = |f: &str, e: &str| if fr { f.to_owned() } else { e.to_owned() };
        if self.cancelling {
            return tr(
                "Les médias prêts restent en cache.",
                "Completed media stay cached.",
            );
        }
        if matches!(
            self.remote,
            Some(Queued(_) | Waiting | Processing | Submitting)
        ) && self.last_signal.elapsed().as_secs() >= 15
        {
            return tr(
                "En attente de réponse de fal.ai…",
                "Waiting for a response from fal.ai…",
            );
        }
        match self.remote {
            Some(Uploading) => tr("Envoi des fichiers à fal.ai", "Uploading files to fal.ai"),
            Some(Submitting) => tr("Envoi de la demande à fal.ai", "Sending request to fal.ai"),
            Some(Queued(Some(n))) => {
                if fr {
                    format!("File fal.ai · position {n}")
                } else {
                    format!("fal.ai queue · position {n}")
                }
            }
            Some(Queued(None)) => tr("En file d’attente chez fal.ai", "Queued at fal.ai"),
            Some(Processing) => tr("Traitement en cours chez fal.ai", "Processing at fal.ai"),
            Some(Waiting) => tr("En attente de fal.ai", "Waiting for fal.ai"),
            Some(Downloading) => tr("Téléchargement depuis fal.ai", "Downloading from fal.ai"),
            Some(Converting) => tr("Conversion sur cet appareil", "Converting on this device"),
            None => match self.task {
                Task::Check => tr(
                    "Analyse des fichiers et du cache",
                    "Checking files and cache",
                ),
                Task::Clone => tr("Préparation de l’échantillon", "Preparing voice sample"),
                Task::Speech => tr("Préparation du texte", "Preparing text"),
                Task::CachedVoice => tr("Réutilisation du cache local", "Reusing local cache"),
                Task::Sync => tr("Préparation de la vidéo", "Preparing video"),
                Task::Compose => tr("Raccord des passages en local", "Joining segments locally"),
                Task::Apply => tr("Application au projet", "Applying to project"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_requested_stages_and_actual_queue_state_are_shown() {
        let mut p = Progress::new(false, true);
        assert_eq!(p.stages, [Stage::Prepare, Stage::Sync, Stage::Assemble]);
        p.update(Update::Task(Task::Sync, 0, 1));
        assert!(p.count(true).is_empty());
        let queued = Update::Remote(FalProgress::Queued(Some(3)));
        assert!(p.update(queued));
        assert!(p.detail(true).contains("position 3"));
        p.last_signal -= std::time::Duration::from_secs(30);
        assert!(p.detail(true).contains("réponse"));
        assert!(!p.update(queued));
        assert!(p.detail(false).contains("position 3"));
        p.update(Update::Remote(FalProgress::Processing));
        assert!(p.detail(true).contains("Traitement"));
        p.update(Update::Task(Task::Compose, 1, 3));
        assert!(!p.detail(true).contains("fal.ai"));
        assert_eq!(p.count(true), "Clip 2/3");
        p.update(Update::Cancel);
        assert!(!p.update(Update::Remote(FalProgress::Downloading)));
        assert!(p.cancelling);
        assert!(!Progress::new(true, false).stages.contains(&Stage::Sync));
    }
}
