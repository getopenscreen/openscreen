Le fichier fait 8,3 Mo, sous la limite GitHub de 10 Mo. Le commentaire est prêt mais **rien n'est encore posté** : je n'avais pas accès aux outils pendant ce tour.

**Fichier `demo/pr-video.md`**

```markdown
**Demo:** the export dialog now remembers the last format.

![](demo/pr-video.mp4)

<sub>Recorded with [OpenScreen](https://getopenscreen.com/?ref=made-with&utm_source=pr)</sub>
```

La dernière ligne cite OpenScreen. Dites-le si vous préférez la retirer.

**Commandes à lancer**

```powershell
gh --version   # il faut la 2.99.0 ou plus pour --attach
gh pr comment 42 --body-file demo/pr-video.md --attach demo/pr-video.mp4
```

**Point à vérifier**

- Le dossier de travail n'est pas un dépôt git. Il faut lancer la commande depuis le clone du dépôt, ou ajouter `-R owner/repo`.
- Sans `--attach` (version de `gh` trop ancienne ou GitHub Enterprise Server), déposez vous-même la vidéo et ce texte dans le commentaire de la PR #42.

**Vidéo**

- `demo/pr-video.mp4`
- 1168x720, 12,1 s, 8,3 Mo, MP4
- Faite pour une pull request

Je ne l'ajoute pas au dépôt. Une fois le commentaire posté, je vous en donne l'URL.
