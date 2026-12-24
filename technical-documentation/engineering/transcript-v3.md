# OpenScreen · Édition par le texte, voix et caméra

Cette spécification remplace la proposition initiale. Les décisions prises en séance priment sur les anciens scénarios. Les exemples décrivent des résultats attendus, indépendamment du langage, de la plateforme et des fournisseurs. Les hypothèses à valider sont regroupées en fin de document.

## 1. Ce que l’utilisateur contrôle

Je peux corriger un sous-titre sans toucher à la prise, refaire une voix sans refaire l’image, refaire une caméra sur la voix en place ou préparer les deux ensemble. Je peux intervenir sur un silence, un fragment de phrase, un clip entier ou une sélection traversant plusieurs clips. Je peux revoir tous mes choix avant une génération groupée.

Trois gestes ont des conséquences distinctes.

| Geste | Texte et montage | Voix et caméra |
| --- | --- | --- |
| Écrire, remplacer ou effacer | Met à jour immédiatement les sous-titres et leur position sur la timeline | Conserve les prises |
| Couper ou insérer un clip | Modifie la durée de lecture | Exclut la plage coupée ou crée une plage sur image figée |
| Préparer puis appliquer | Préparer reste réversible | « ✧ Générer… » ouvre la revue. Seuls « Générer » ou « Appliquer » exécutent le lot |

Masquer le visage relève des layouts. Couper le son indépendamment du texte relève du montage audio. Aucun de ces réglages ne figure dans le menu de préparation.

## 2. Écrire dans le temps

Le texte se lit et se modifie en continu. Aucune bascule de mode. Le curseur traverse les jonctions de clips sans intervention. Le montage distingue deux supports.

**Mise en page.** La surface standard reprend la zone de texte continue de la maquette. Aucun horodatage, numéro de clip, rail de contrôle ou rangée de points. Les blancs restent sélectionnables. Le texte utilise toute la largeur, sans rupture fondée sur le nombre de secondes. Une séparation de paragraphe distingue les clips fixes. Une insertion reste intégrée au texte avec un fond discret. Le pied du panneau présente « Enregistrer » et « ✧ Générer… ». La restauration se trouve dans les options secondaires.

**Courbe audio des clips.** Chaque clip affiche la forme d’onde réelle de ce qu’on entend, en deux courbes en miroir. La voix monte : le micro, ou la voix générée qui le remplace. Le son système et les pistes ajoutées descendent, en plus clair. Sans autre son que la voix, sa courbe occupe toute la hauteur. Une ancienne prise, dont la piste est déjà mélangée, garde une seule courbe pour son propre son. Des pointillés clairs la remplacent seulement là où un texte n’a pas encore de voix synchronisée. Leurs lobes décrivent une estimation de temps et non une intensité mesurée. Aucun pointillé sur les blancs. Dès que la voix est générée ou synchronisée, la forme d’onde réelle revient. Le tout se recalcule localement à chaque saisie, suppression, coupe ou annulation, sans appel réseau, et reste absent du rendu exporté.

**Le texte suit la voix générée.** Chaque mot prend l’heure où la voix le dit, reconnue en local dans le son. Une voix générée par une version plus ancienne est écoutée une fois, à l’ouverture du projet, sans nouvelle génération. Si sa prise a été coupée, chaque mot va avec le morceau de son qui le contient. Un mot dont le son n’existe plus reste où il est écrit. La mesure des silences est la même pour l’enregistrement d’origine, une prise faite dans l’onglet et une voix générée : aucun mot ne déborde sur une pause.

**Enregistrer sa voix.** Toutes les voix se gèrent dans cet onglet. Aucune n’apparaît en pilule sur la timeline. « Enregistrer », ou la touche V depuis le montage, ouvre l’onglet et lance la prise au curseur du texte, sinon à la tête de lecture. Le micro est celui choisi dans l’enregistreur. Pendant la prise, Échap annule. « Terminer », Entrée, Espace ou V placent la voix. Les autres touches attendent. Quitter l’onglet termine la prise. La prise suit exactement la règle de la frappe : la vidéo défile sans son tant qu’il reste du temps libre, puis l’image s’arrête et la suite de la voix entre dans un clip inséré à cet endroit. Une sélection est remplacée. Le texte suivant n’est jamais effacé. Dans un clip déjà inséré, une prise suit la règle de la frappe : elle remplace la sélection, remplit le temps libre, puis le clip s’allonge. Le reste de son texte, de sa voix et de sa caméra ne change pas. La prise s’arrête seule au bout de cinq minutes. Les mots reconnus en local entrent dans le texte à leur calage réel. Sans mot reconnu, la voix est gardée et le panneau le dit. Une prise muette n’est pas ajoutée. Le fichier va dans le dossier des enregistrements. Ces règles sont les mêmes sur Windows, macOS et Linux. Le tout s’annule en un geste. Les voix off ajoutées en 2.5 restent audibles et se suppriment depuis **⋯**.

**Sons importés.** Une musique ou un effet placé après une insertion se décale avec les images. Un son déjà en cours à cet endroit continue sans coupure.

**Image en mouvement de durée fixe.** La saisie remplit d’abord le temps libre au curseur : silence, ou vide laissé par un texte effacé. Quand il n’y en a plus, au milieu comme à la fin d’un clip, un clip s’insère automatiquement et la frappe continue dedans. Le texte suivant n’est jamais effacé et garde son calage sur ses images.

**Durée d’une lettre.** Chaque lettre a sa durée, la ponctuation n’en a pas. Effacer une lettre raccourcit le mot et laisse sa durée libre juste après. La retaper rend au mot son calage d’origine. Un mot n’est jamais partagé entre la vidéo et un clip inséré : il se resserre jusqu’à environ 1,25 fois un débit normal, puis passe en entier dans le clip.

**Caméra d’une pause.** Pas de voix, pas de caméra, sauf dans une pause courte. À la génération, une pause vue moins de 5 s entre deux images avec caméra la garde : voix, pause et voix d’un même clip partent en une seule synchro labiale. Le début et la fin du montage comptent comme une image avec caméra. Une pause plus longue, ou suivie d’un clip sans caméra, la perd juste après le dernier mot, avec la transition des layouts. Déplacer ou couper un clip ne relance rien. Une pause d’une prise non modifiée garde toujours sa caméra.

**Pauses.** Est libre tout moment sans voix, ou dont la voix est effacée dans le texte. C’est le son qui dit où est le silence, jamais la transcription. Les plages de voix sont gardées avec le projet et s’appliquent aussi aux originaux restaurés. Sans fichier de voix séparé, tout le son de la vidéo est écouté : une musique forte peut y cacher une pause. Un blanc est large comme le texte qui y tient, et offre une position de curseur par lettre (0,08 s) au clic, aux flèches et à la sélection.

**Retaper.** Effacer des lettres puis taper les mêmes rend l’état de départ, quel que soit le débit du mot. Seul un texte plus long que l’original peut demander un clip.

**Espaces.** Le premier espace après un mot sépare et ne prend pas de temps. Les suivants avancent dans le silence. Devant un texte, sans temps libre, ils allongent la pause dans un clip inséré.

**Image figée extensible.** Elle vient de la frappe, du micro, ou de clic droit puis « Insérer un clip ». Le texte peut y grandir ou rétrécir. Sa durée de parole déplace les éléments suivants sans écraser leurs mots. L’image reste figée. Un fond discret dans le texte et une teinte dédiée sur la timeline identifient cette insertion. Vidée de son texte, elle disparaît.

Retour arrière et Suppr agissent caractère par caractère. Ctrl+Retour arrière et Ctrl+Suppr effacent un mot sans créer de coupe. Sur Mac, Option+Retour arrière suit la même règle. Revenir dans une insertion après avoir placé le curseur ailleurs conserve son élasticité. Effacer un mot entier sur un support fixe laisse une plage vide de même durée, encore sélectionnable, à peu près aussi large que le texte qui peut la remplir. La voix y reste audible. Cette place est libre pour l’écriture même si l’ancienne voix joue encore. Effacer dans une insertion sans voix réduit sa durée. Dès qu’une insertion a une voix, enregistrée ou générée, ses mots gardent leur heure et leur son : le texte tapé ouvre l’insertion à cet endroit et la suite se décale, et un mot effacé laisse sa place comme sur un support fixe. Seuls les mots tapés attendent une voix.

**Exemple.** « chocolat, » : effacer le T puis le retaper ne change rien, la virgule reste. Entre deux mots qui se touchent, un mot ajouté ouvre un clip. Un mot effacé puis remplacé par un plus long remplit le vide, puis continue dans un clip.

### Couper le montage

Sélectionner puis utiliser la commande de coupe. Le texte reste visible, barré. Une seule pilule rouge représente une coupe continue, même sur plusieurs clips ou sur toute la scène. Sa corbeille restaure la plage. Cliquer sur le texte ne restaure rien. Le curseur et les suppressions franchissent la coupe sans en modifier le contenu ni rester bloqués. Les commandes groupées et la génération ignorent les plages coupées. Une sélection entièrement coupée ne produit aucune opération.

### Lecture et saisie

La timeline et les sous-titres reflètent chaque modification du texte, des coupes et des insertions dès la saisie. Seule la modification des prises attend une confirmation. Un clic dans le texte situe la tête de lecture. **Une seule position.** Le curseur du texte et la tête de lecture sont le même trait, à l’instant exact de la timeline, y compris au milieu d’une lettre, dans les blancs et les insertions. Déplacer la tête de lecture déplace donc le curseur, sans recalage au relâchement. La saisie part de la limite de lettre la plus proche. À une jonction, le passage suivant porte le trait, sauf si le curseur est placé après le mot précédent. Le trait prend la couleur de l’application quand le texte a le clavier, l’orange quand la saisie va insérer un clip. Le déplacement dans la timeline préserve la sélection et l’historique.

### Annuler et restaurer

Ctrl+Z, ou ⌘Z sur Mac, annule un geste. Chaque geste annule sa propre modification, comme dans la maquette. Une coupe traversant plusieurs clips, une insertion, un lot appliqué et une restauration constituent chacun un geste. Aucune fenêtre d’historique. Une commande discrète « Restaurer les originaux… » demande confirmation en précisant que le script, ses coupes, ses insertions et les prises générées seront remplacés par les prises et transcriptions d’origine. Annuler la confirmation laisse tout intact. La restauration préserve les fichiers, les autres pistes et les réglages indépendants. Les originaux doivent survivre à la réouverture du projet. Si la provenance est ambiguë, ne pas restaurer silencieusement.

## 3. Ce que signifie un passage

Un passage désigne un intervalle local d’une occurrence de clip, début inclus et fin exclue. Il existe même sans mot, sans prise ou sans caméra. Pour traiter une sélection, la découper aux limites où changent le support, les sources, le calage, la coupe ou les décisions applicables. Une découpe interne ne multiplie pas les gestes d’annulation.

Conserver séparément pour chaque intervalle

- le texte éditable et son calage, y compris les blancs,
- la prise en lecture, son identité, la parole qu’elle représente ou le silence,
- la caméra en lecture, absente, parlante ou au repos, et la prise et le calage auxquels elle est liée,
- les choix préparés pour la voix et la caméra, avec la version des entrées visées.

L’état en lecture décrit ce qui joue. L’état prévu décrit ce qui jouerait après application des choix préparés. Le même calcul produit les deux, avec ou sans préparation. La saisie ne crée aucune préparation. Les actions de préparation modifient seulement l’état prévu. Ne jamais enregistrer une couleur, un compteur ou un indicateur « synchronisé » indépendant des données qui le déterminent.

### Transcription dans les deux sens

**Seule la voix de l’utilisateur alimente le transcript.** Elle vient du micro de la prise, puis des voix générées ou réenregistrées à partir d’elle. Le son système et les pistes audio importées, musique ou effets, n’y entrent jamais. Chaque enregistreur garde donc deux fichiers à côté de la prise, `-voice.wav` pour le micro et `-system.wav` pour le son système, vides quand la source était coupée. Sans micro, il n’y a rien à transcrire. Une ancienne prise et une vidéo importée n’ont que leur propre piste : c’est elle qui est transcrite, et le texte déjà présent dans un ancien projet reste tel quel.

Une transcription décrit une prise identifiée. Générer une voix à partir d’un texte crée une nouvelle prise. La retranscrire est possible sans relancer la synthèse. Une transcription tardive d’une ancienne prise ne remplace ni la prise courante ni le texte édité. En cas de conflit, préserver la saisie et soumettre le remplacement ou le recalage à l’utilisateur. Un nouveau texte invalide les demandes devenues obsolètes sur la seule plage touchée. Ne jamais générer silencieusement une ancienne formulation.

## 4. Deux parcours exclusifs

Dans le transcript standard, conserver le fond des insertions et le barré des coupes. Aucun soulignement d’état. La frappe, y compris dans une insertion, ne prépare rien. « ✧ Générer… » ouvre la modale sans lancer de traitement. La table de préparations par type de clip est retirée.

### Mode simple

Les deux interrupteurs sont initialement actifs. Désactiver la voix désactive et verrouille la caméra. Le plan se calcule sur les prises en lecture, hors coupes. Seules les couches en écart ou rendues incompatibles par l’opération sont concernées.

| Voix | Caméra | Stratégie commune aux deux modes |
| --- | --- | --- |
| Non | Non | Supprimer les voix décalées et leurs caméras. Retirer également les caméras décalées sur une voix correcte, en conservant cette voix. Aucune synthèse. |
| Oui | Non | Créer ou resynchroniser les voix nécessaires. Retirer les caméras devenues ou déjà incompatibles. |
| Oui | Oui | Préparer les voix nécessaires puis ajouter ou synchroniser les caméras sur la prise prévue. |

Un média absent ne donne lieu à aucune suppression. Un passage intact reste intact. Une caméra manquante sur une voix correcte ne justifie jamais de remplacer cette voix. « Supprimer » retire le média de la lecture sur la plage concernée. Le texte, la durée et les fichiers sources restent disponibles. La suppression est annulable.

### Mode avancé

Le contrôle avancé est une modale distincte. Le texte y est en lecture seule. Corriger le texte se fait dans le transcript standard, qui conserve les choix encore valides et recalcule les seuls passages touchés. « Contrôle avancé des voix et caméras » reprend le plan simple une fois. La modale montre les couleurs, le texte et les trois stratégies globales. Chaque stratégie recalcule les choix sur les écarts des prises en lecture. Les reprises volontaires sur les plages synchronisées sont conservées.

**Menu du passage.** Un clic choisit le passage, un glisser choisit les mots touchés, toujours entiers. Le menu Voix et Caméra flotte juste sous la sélection, ou au-dessus faute de place. Il ne masque jamais la sélection et n’occupe aucune place fixe dans la modale, dont la hauteur suit le texte. Échap ferme le menu, puis la modale.

« Retour au récapitulatif » affiche le lot avancé sans interrupteurs. « Modifier la préparation avancée » rouvre ce même lot. Annuler la modale ne supprime pas les choix. Seul un retour explicite au mode simple après confirmation réinitialise les personnalisations.

| Piste | Garder | Générer | Supprimer |
| --- | --- | --- | --- |
| Voix | Laisser la prise en lecture | Prononcer le texte ou préparer le silence sur un blanc | Retirer la voix et obligatoirement la caméra |
| Caméra | Conserver la caméra | Suivre la voix prévue ou rester au repos sur le silence | Retirer uniquement la caméra |

Supprimer la voix sélectionne et verrouille « Supprimer » sur la caméra. Générer un silence sur un blanc reste différent de supprimer la voix. Dans le premier cas un visage au repos est possible. Dans le second la caméra disparaît. Retirer une préparation du lot préserve les prises.

Sur une sélection mixte, aucune ligne présélectionnée. Appliquer seulement les lignes renseignées, sous réserve de la dépendance de suppression. Une modification ultérieure du texte invalide les demandes sur les seules plages modifiées.

## 5. Arbre de décision unique

1. Écarter les coupes et plages sans durée.
2. Partir de la prise en lecture. Si une voix est demandée, projeter une nouvelle prise sur le texte courant, ou un silence sur un blanc.
3. Partir de la caméra en lecture. Si une caméra est demandée, la projeter sur la prise obtenue en 2 ou au repos sur le silence.
4. Évaluer les deux relations indépendamment sur ce résultat. Garder les deux réponses même si une seule est affichée.
5. Déduire l’affichage et les opérations disponibles. À validation réussie, appliquer le résultat prévu. À entrées égales, aucun écart nouveau ne doit apparaître par le seul fait de valider.

| Relation | Accord | Écart |
| --- | --- | --- |
| Texte et voix | Texte correspondant à la prise, ou blanc silencieux | Texte sans voix, texte différent ou voix sur un blanc |
| Voix et caméra présente | Caméra liée à la prise et au calage prévus, ou visage au repos sur silence | Autre prise, autre calage, visage parlant sur silence ou au repos sur parole |
| Caméra absente | Silence | Voix audible sans caméra, quelle que soit son origine |

### Lecture visuelle en contrôle avancé uniquement

Un seul soulignement couvre le passage, espaces compris. Appliquer la première ligne vraie.

| Priorité | Condition | Trait |
| --- | --- | --- |
| 1 | Texte et voix en écart | Orange |
| 2 | Voix et caméra en écart | Violet |
| 3 | Préparation en attente | Bleu |
| 4 | Synchronisé sans préparation en attente, quelle que soit la provenance | Texte blanc sans soulignement |

La timeline indique les médias en lecture par plage. Un clip hétérogène indique « Médias mixtes ». Une préparation seule ne change pas cette indication. La provenance des prises ne modifie jamais le soulignement. Une voix sans caméra est en violet si le texte correspond. Un blanc silencieux sans caméra reste sans trait.

## 6. Revue du lot

Les interrupteurs et les trois boutons avancés appellent le même calcul. Le récapitulatif compte les passages et leur durée sans compter deux fois une voix et sa caméra. Il indique la durée concernée par des suppressions. « Générer » exécute le lot. « Appliquer » suffit si aucune génération n’est requise. L’action est désactivée sur un lot vide. Une seule annulation restaure le montage précédent.

## 7. Scénarios de référence pour la migration

| Cas | Situation et geste | Résultat attendu |
| --- | --- | --- |
| T01 | Disponibilité inférieure, égale ou supérieure à la saisie | L’excédent entre dans un clip inséré, la suite reste intacte |
| T02 | Écrire à la jonction de deux clips fixes | Poursuite transparente, durées inchangées |
| T03 | Effacer un mot puis une lettre | Blanc minuté puis correction fine, audio conservé |
| T04 | Insérer en tête, au milieu ou en fin | Image figée extensible, suite préservée |
| T05 | Couper toute la scène puis restaurer | Une pilule, aucune cible pendant la coupe, restauration complète |
| T06 | Retour arrière au bord d’une coupe | Franchissement sans restauration |
| P01 | « Messieurs, bonjour… » avec voix et caméra d’origine. Préparer la voix seule | Violet avant et après validation, caméra en lecture préservée |
| P02 | Même phrase, préparer les deux | Bleu puis blanc sans soulignement, caméra liée à la nouvelle prise |
| P03 | Corriger uniquement le sous-titre et garder la prise | Orange en mode avancé, prise intacte |
| P04 | Effacer une parole sur un clip filmé | Aucune préparation à la frappe. Avec les deux interrupteurs actifs, silence et visage au repos. Avec les deux inactifs, retrait des deux pistes sur la plage |
| P05 | Insertion préremplie entre un clip filmé avec voix et un clip voix seule | Aucune préparation à la création. Les deux interrupteurs actifs préparent voix et caméra |
| P06 | Caméra seule sur blanc silencieux | Visage au repos, aucune synthèse vocale |
| P07 | Refaire uniquement une caméra sur un passage synchronisé | Même prise, régénération caméra conservée par les raccourcis |
| P08 | Sélection mixte de parole et de silence | Aucune présélection, caméra seule applicable à tous |
| P09 | Choisir « Aucun » puis synchroniser | Tous les écarts concernés sont repris |
| P10 | Comparer les trois couples de switches aux trois actions avancées | Plans identiques à entrées égales |
| P11 | Générer une voix, la retranscrire, recevoir un ancien résultat | Préserver la version actuelle et les corrections |
| P12 | Demander la synchronisation deux fois | Aucune opération en double |
| P13 | Taper « Hello » après la première phrase filmée | Aucun soulignement ni entrée automatique, lecture intacte |
| P14 | Retirer une préparation avancée et rouvrir le panneau | Aucun réajout automatique |
| P15 | Comparer les clips voix seule et caméra seule | Voix seule en violet. Caméra au repos sur silence sans trait |
| P16 | Supprimer la voix sur une plage filmée | Caméra supprimée et verrouillée sur cette plage. Annulation commune |
| P17 | Rouvrir une préparation avancée | Aucun interrupteur au retour, exceptions intactes |
| P18 | Désactiver la voix | Caméra désactivée et verrouillée, aucune génération |
| T07 | Scrubber en avant puis en arrière au milieu d’une sélection | Trait mobile sur le texte et les blancs, sélection inchangée |
| T08 | Effacer, annuler, couper deux clips puis annuler | Audio conservé à la frappe et une annulation par geste |
| T09 | Appliquer, restaurer, annuler la restauration et rouvrir | Original durable, autres pistes intactes |
| T10 | Modifier un passage après préparation avancée | Seuls les choix devenus obsolètes disparaissent |
| T11 | Insérer « Salut », cliquer ailleurs, revenir à la fin, écrire « tout va bien » puis effacer un mot | Une insertion qui grandit et rétrécit, texte des voisins intact |
| T12 | Ctrl+Retour arrière sur une parole, puis Ctrl+Suppr | Effacement de mots, aucune coupe ni suppression de prise |
| T13 | Insérer du texte dans un silence puis annuler | Pointillés à la place de la courbe sur la seule plage du texte, puis retour de la courbe réelle. Une voix effacée donne des pointillés plats jusqu’à la génération |
| T14 | Parler pendant qu’une vidéo joue sur l’ordinateur, puis importer une musique | Le transcript ne contient que les mots de l’utilisateur |

Ces cas sont des critères de recette. Leur présence dans ce tableau ne constitue pas un résultat de test.

## 8. Points ouverts et limites de la simulation

- **Convention à éprouver.** Le violet signale aussi une caméra absente sur une voix audible, enregistrée ou générée. La stratégie voix et caméra inclut ces passages. La génération reste facultative.
- **Temps de parole.** Une lettre écrite dans un silence dure 0,08 s, pour toutes les langues. Un texte retapé reprend le débit de l’original. La précision aux frontières de mots, le recalage et la durée minimale d’une insertion vide restent à définir.
- **Contexte hétérogène.** Le traitement des écarts de ponctuation et la gestion d’une provenance inconnue restent à préciser.
- **Intégration.** La simulation ne fait ni transcription, ni synthèse, ni rendu réel. Pour l’application, identifier les prises et calages de façon durable, vérifier les entrées avant d’appliquer un résultat asynchrone, conserver les originaux en cas d’échec et utiliser les mêmes prises en aperçu et à l’export. Le regroupement des appels et la cohérence des paramètres de génération restent à tester sur les fournisseurs réels.

