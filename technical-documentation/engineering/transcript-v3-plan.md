# Plan de migration du transcript V3

La [spécification](transcript-v3.md) fixe le contrat. La maquette explique les gestes. Les tests de migration portent sur les applications natives.

| Étape | Travail et frontière du code | Critère de sortie |
| --- | --- | --- |
| 1. Modèle partagé | Dans openscreen-core, projeter les occurrences en plages temporelles. Séparer script, prises réelles, références source et intentions temporaires. | Fixtures communes avec doublons, clips vides, caméras seules, silences, coupes et jonctions. |
| 2. Écriture | Remplacer le panneau sur les trois OS. Brancher uniquement la saisie, le menu d’insertion, la coupe, le défilement, le repère de lecture et les sous-titres. | T01 à T08 et T11 à T13 avec frappe au clavier, collage et déplacements bidirectionnels. Aucune synthèse implicite. |
| 3. Revue | Une seule fonction pure déduit les opérations, le statut avancé et le récapitulatif. Réutiliser le même plan pour les trois stratégies. Clés stables par occurrence, plage et version de prise. | Toutes les lignes P, sélection mixte, garde des exceptions hors sélection, retour avancé sans interrupteurs. |
| 4. Exécution | Adapter les connecteurs existants de transcription, synthèse et caméra au lot figé. Vérifier les versions au retour. Publier atomiquement les prises validées et les exclusions. | Test hors ligne puis essais autorisés sur médias de QA. Annulation, erreurs, réponse tardive, silence, avatar au repos, aperçu et export identiques. |
| 5. Persistance | Sauvegarder la référence initiale avec le projet, migrer les projets anciens sans détruire les sources, partager la pile de commandes. | T09 et T10 après sauvegarde, changement de projet et relance. |
| 6. Qualification | Construire les trois binaires depuis la même révision, enregistrer leurs empreintes. Piloter via Refract et Computer Use. | Captures inspectées par étape, contrôles des médias et de l’export, ancien et nouveau résultat séparés dans la matrice. |

La promotion stable exige le passage complet de la checklist. Les captures de démonstration isolent les problèmes d’interface. Elles ne couvrent ni les fournisseurs réels ni le rendu final.
