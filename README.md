# Explorateur RS

Explorateur de fichiers pour Windows 11, en Rust, avec l'interface de celui de Windows.
Projet indépendant, sans lien avec Microsoft.

## Installer

[Télécharger `Explorateur-RS-Setup.exe`](https://github.com/adrien654/explorer-rust/releases/latest) (Windows 11, 64 bits). Il installe le programme pour tous les comptes, dans
`C:\Program Files\Explorateur RS`, avec un raccourci dans le menu Démarrer. Le retrait se
fait depuis Paramètres > Applications. L'Explorateur de Windows n'est pas modifié.
`/S` installe ou désinstalle sans question.

Pour refaire l'installateur : `installer\construire.cmd`. Il n'est pas signé : SmartScreen
peut donc avertir au premier lancement.

## Compiler et lancer

```powershell
cargo build --release
.\target\release\explorer-rs.exe            # Accueil
.\target\release\explorer-rs.exe D:\Photos  # un dossier par onglet
```

L'exécutable est autonome. Réglages, onglets et journal : `%LOCALAPPDATA%\ExplorerRs`
(`EXPLORER_RS_DATA` permet de choisir un autre dossier).

## Paramètres (roue crantée, ou Ctrl+,)

Dix thèmes ; celui de Windows 11 est le choix par défaut et suit le mode clair ou sombre du PC.

| Fonction | Au départ | |
| --- | --- | --- |
| Double volet | non | Ctrl+Maj+D ; F6 change de volet ; copier ou déplacer vers l'autre par clic droit ou en glissant |
| Dossiers dépliables | non | Flèche dans la liste Détails, ou touches Droite et Gauche |
| Taille des dossiers | non | Calculée en arrière-plan, dossiers locaux seulement ; permet aussi de trier |
| Recherche instantanée | oui | Pendant la saisie ; sur un partage réseau, il faut valider par Entrée |
| Masquer les fichiers « .nom » | non | Traités comme des éléments masqués |
| Mise à jour | | Bouton en haut du panneau : cherche la dernière version, l'installe, puis rouvre vos onglets |
| Explorateur par défaut | non | Version installée seulement ; voir ci-dessous |

« Explorateur par défaut » ouvre ici les dossiers, les lecteurs et Win+E, pour votre compte
seulement. Le réglage se retire au même endroit, et la désinstallation l'annule pour les comptes
dont la session est ouverte ; dans un autre compte, décochez-le avant de désinstaller.
Le Bureau, la barre des tâches, le Panneau de configuration, les fenêtres « Enregistrer sous » et
« Afficher dans le dossier » restent ceux de Windows.

## Pourquoi il résiste aux plantages

L'Explorateur de Windows charge dans son propre processus les extensions d'autres
logiciels (aperçus, icônes, menus) : si l'une tombe, tout tombe. Ici :

| Problème | Protection |
| --- | --- |
| Extension qui plante ou se bloque | Icônes, miniatures et dossiers virtuels sont lus par des processus `--worker`, tués et relancés si besoin |
| Copie, corbeille, menu classique, propriétés | Un processus `--op` par opération |
| Disque ou réseau lent | Aucun accès disque sur le fil de l'interface |
| Bogue dans l'interface | L'erreur est interceptée à chaque image, l'onglet est rechargé |
| Serveur réseau muet | Interrogé à part : l'Accueil, les icônes et les dossiers locaux n'attendent pas |
| Dossier modifié sans arrêt ou supprimé pendant l'affichage | Relectures espacées ; retour au dossier parent |
| Coupure de courant pendant l'enregistrement des réglages | Écriture complète sur le disque avant remplacement, et copie précédente gardée |
| Fenêtre fermée pendant une compression ou une extraction | L'opération se termine avant que le programme ne s'arrête |
| Arrêt brutal de l'interface | Un petit processus parent la relance avec ses onglets (3 fois par minute au plus) |

## Sécurité

| Risque | Protection |
| --- | --- |
| Fichier piégé qui exploite un lecteur d'icônes ou de miniatures | Lu par un processus cloisonné : intégrité basse, aucun privilège, aucun programme enfant, mémoire limitée |
| Dossier qui fait envoyer l'identifiant Windows à un serveur (`.lnk`, `.url`, `.library-ms`, `desktop.ini`…) | Ces fichiers sont examinés avant ; ceux qui visent le réseau reçoivent une icône générique |
| Accueil qui contacte les serveurs des fichiers récents | Ces éléments gardent une icône générique, sans date ni aperçu |
| Archive qui écrit hors de son dossier, ou « bombe » | Extraction à part, sans pouvoir lancer de programme, liens retirés, arrêt avant de remplir le disque |
| Fichier venu d'Internet | Avertissement de Windows conservé, marque recopiée sur les fichiers extraits |
| `photo.jpg.exe`, caractères qui inversent le nom | Extension toujours affichée, confirmation avant ouverture |
| Faux `cmd.exe` ou fausse DLL dans le dossier affiché | Programmes et DLL pris dans System32 seulement |
| Fausse mise à jour | Setup pris en HTTPS sur la page GitHub du projet, empreinte SHA-256 contrôlée, fichier verrouillé jusqu'à la fin de l'installation, jamais de retour à une version plus ancienne |
| Remplacement du programme | Program Files n'est modifiable que par un administrateur |
| Programme par défaut détourné | L'option n'accepte que la version de Program Files et n'écrit que dans votre compte |
| Dossier ouvert par un programme administrateur | Rouvert sans droits élevés |

Limite : le menu classique et les propriétés chargent les extensions des autres logiciels avec
vos droits, comme l'Explorateur de Windows, mais dans un processus à part.
Le setup n'est pas signé : la confiance dans une mise à jour repose sur le compte GitHub du projet.

Le programme ne contacte Internet que si vous cliquez sur « Mettre à jour ».

## Code

- `src/app.rs` : état, onglets, actions, clavier
- `src/ui/` : dessin (barres, volets, contenu, menus)
- `src/fs.rs`, `src/loc.rs` : dossiers, tri, recherche, adresses
- `src/shell/` : tout ce qui touche à Windows, dont les processus isolés
- `src/shell/secure.rs`, `src/archive.rs` : cloisonnement, fichiers piégés, archives
- `src/sizes.rs` : taille des dossiers
- `installer/` : installateur et désinstalleur
- `src/update.rs` : mise à jour
- `src/supervisor.rs` : relance après un arrêt brutal

## Tests

```powershell
cargo test
```

`tests/isolation.rs` provoque de vrais plantages et blocages dans les processus isolés.
`tests/attacks.rs` ouvre des fichiers piégés ; `cargo test --test attacks -- --ignored` affiche en
plus, un instant, l'avertissement réel de Windows. L'installateur a ses tests dans `installer/`.
`cargo build --features uitest` ajoute le pilotage de l'interface par script
(`EXPLORER_RS_SCRIPT`, voir `src/uitest.rs`).

## Licence

[GPL-3.0](LICENSE) : chacun peut utiliser, modifier et redistribuer ce programme, à condition de
partager le code de sa version sous la même licence.
