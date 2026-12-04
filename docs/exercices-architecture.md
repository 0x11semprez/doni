# Exercices : comprendre et maintenir Doni

Ce parcours sert à apprendre l'architecture de Doni en lisant le code, en le modifiant et en le cassant. Les exercices sont rangés par niveau. Fais-les dans l'ordre : chaque niveau suppose le précédent.

Règles :

- Travaille sur une branche jetable (`git switch -c learn/exos`). Ne merge rien.
- Avant d'ouvrir un fichier, écris ta réponse ou ta prédiction. Ensuite seulement, vérifie dans le code.
- Les solutions sont à la fin, repliées. Ne les ouvre qu'après avoir essayé.

Carte rapide du pipeline :

```
source .doni
  -> Lexer::tokenize()        src/lexer/tokenizer.rs     -> Vec<Token>
  -> Parser::parse()          src/parser/parse.rs        -> Program (AST, src/parser/ast.rs)
  -> Interpreter::run()       src/interpreter/eval.rs    -> AudioCommand
  -> CommandSink::send()      PlaybackSink / VecSink
  -> AudioEngine (rtrb)       src/audio/engine.rs        -> callback cpal -> carte son
```

Outils fournis par la CLI (`src/cli/args.rs`) :

```bash
cargo run -- --dump-tokens examples/hello.doni
cargo run -- --dump-ast examples/hello.doni
cargo run -- -e 'meta { println << "salut"; }'
cargo run -- fmt --check examples/*.doni
```

---

## Niveau 1 : suivre une ligne de bout en bout

But : savoir où vit chaque étape et quelle donnée passe d'une étape à la suivante.

### 1.1 Dessine le pipeline de mémoire

Sans regarder le code, dessine sur papier le trajet de `drake.play();`, du texte jusqu'au haut-parleur. Pour chaque flèche, écris le type Rust qui circule (`String`, `Vec<Token>`, `Program`, `Value`, `AudioCommand`...). Ensuite, compare avec `src/main.rs` (fonction `run_source`) et corrige ton dessin.

### 1.2 Lis les tokens

Lance `--dump-tokens` sur `hello.doni`.

1. Combien de tokens produit la ligne `sound drake = load("./Drake - God's Plan.mp3");` ?
2. Pourquoi `load` sort-il avec un `TokenKind` à lui, différent de `Identifier` ? Trouve la ligne qui décide ça.
3. Que contient `Span`, et qui en a besoin plus loin dans le pipeline ?

### 1.3 Lis l'AST

Lance `--dump-ast` sur `examples/demo.doni`.

1. Trouve la représentation de `load("drums.wav")??.expect("drums not found")`. Dessine l'arbre : qui est le parent de qui ?
2. Dans l'AST, `println << a << b` donne un `PrintLn` avec `parts`. Pourquoi `<<` n'est-il pas un opérateur binaire dans l'AST ?

### 1.4 L'ordre d'exécution

Écris un fichier où `realtime` apparaît en premier, puis `meta`, puis `constructor`. Chaque bloc contient un `println`. Prédis l'ordre d'affichage, puis vérifie. Trouve dans `Interpreter::run` la ligne qui l'explique.

### 1.5 Qui utilise le lexer et le parser ?

Avec `grep -rn "Lexer::new\|Parser::new" src`, liste tous les endroits qui lancent le lexer ou le parser. Pour chacun, dis pourquoi il en a besoin. Question à garder en tête : si tu changes la grammaire, quels outils peuvent casser ?

---

## Niveau 2 : prédire avant d'exécuter

But : construire un modèle mental juste. Pour chaque snippet, écris ta prédiction exacte (sortie ou message d'erreur, et quel étage le produit : lexer, parser ou interpréteur). Lance ensuite avec `cargo run -- -e '...'`.

```doni
meta { println << 42; }
```

```doni
meta { println << x; }
```

```doni
meta { println << "pas fini; }
```

```doni
constructor { sound s = 3; }
```

```doni
meta { println << abs(-2.5); }
```

```doni
meta { x.play(); }
```

```doni
constructor { } constructor { }
```

```doni
meta { println << 1 + 1; }
```

Pour chaque erreur, trouve le `ErrorCode` (E001...E010) dans `src/error/report.rs`. Note les erreurs qui n'ont pas de code : c'est une incohérence à retenir.

---

## Niveau 3 : petites modifications guidées

But : toucher chaque étage une fois. Pour chaque exercice, écris d'abord un test qui échoue, puis fais-le passer. Termine toujours par `cargo test && cargo clippy -- -D warnings && cargo fmt --check`.

### 3.1 Nouveau mot-clé (lexer seulement)

Ajoute un mot-clé `loop` qui produit `TokenKind::Loop`. N'écris rien dans le parser.

- Quel fichier modifies-tu ?
- Le formateur et la coloration (`tree-sitter-doni/`, `editors/`) connaissent-ils ce mot-clé ? Que faut-il changer pour qu'ils le connaissent ?
- Que devient un programme qui avait une variable nommée `loop` ?

### 3.2 Nouvelle méthode d'analyse (interpréteur seulement)

Ajoute `s.isMono()`, qui retourne `Int(1)` si le son a 1 canal, sinon `Int(0)`.

- Ajoute la branche dans `eval_method_call`.
- Ajoute un test unitaire avec un `Sample` généré (regarde comment les tests existants fabriquent des sons, et le crate `hound` pour les fixtures).
- Pourquoi n'as-tu pas besoin de toucher le parser ?
- Le LSP propose-t-il `isMono` en complétion ? Regarde `src/lsp/completions.rs`. Que conclus-tu sur la duplication de la liste des méthodes ?

### 3.3 Nouvelle commande audio (traverse tout le système)

Ajoute `s.pan(x)`, avec `x` entre -1.0 (gauche) et 1.0 (droite).

1. Ajoute une variante à `AudioCommand` (`src/audio/command.rs`).
2. Ajoute un champ `pan` à `PlayingSource` et applique-le dans `mix_into`.
3. Envoie la commande depuis `eval_method_call`.
4. Teste le mixer sans carte son (regarde les tests `mixer_*` dans `engine.rs`).

Questions :

- Le calcul du pan se fait dans le callback audio. Vérifie que ton code n'alloue rien et ne prend aucun lock.
- Que se passe-t-il si `pan()` arrive avant `play()` dans le script ? Compare avec `gain()`, qui a le même comportement. Est-ce un bug ou un choix ?

### 3.4 Nouvelle syntaxe (parser + AST + interpréteur)

Ajoute l'affectation à une variable existante : `x = load("b.wav");`.

- Ajoute une variante à `Statement` dans `ast.rs`.
- Dans `parse_statement`, comment distingues-tu `x = ...;` de `x.play();` ? Combien de tokens dois-tu regarder en avance (lookahead) ?
- Il faut une méthode `assign` dans `Environment`. En quoi diffère-t-elle de `define` quand la variable est dans un scope parent ?
- Le formateur (`src/formatter/mod.rs`) doit-il changer ?

### 3.5 Chemins relatifs

Lance `hello.doni` depuis un autre dossier : `cd /tmp && doni ~/audio/test/doni/hello.doni`. Explique l'erreur. Corrige pour que `load` résolve les chemins par rapport au fichier `.doni`. Indice : regarde le paramètre `base_dir` de `call_stdlib`, et ce que `eval_function_call` lui passe.

---

## Niveau 4 : chasse aux bugs réels

But : apprendre à lire du code avec un regard critique. Chacun de ces problèmes existe dans le code actuel. Pour chacun : trouve-le, explique pourquoi c'est un problème, écris un test ou une mesure qui le prouve, puis propose une correction.

### 4.1 Le coût caché de `play()`

`Value::Sound` contient un `Arc<Sample>`, donc copier un son ne coûte rien. Pourtant, chaque appel à `play()` copie toutes les données audio. Trouve où. Calcule ce que coûte un `play()` pour un MP3 stéréo de 3 minutes à 44,1 kHz en `f32`.

### 4.2 Une désallocation sur le thread audio

La règle du projet dit : aucune allocation dans le callback audio. Une libération de mémoire (`free`) a les mêmes risques qu'une allocation. Suis le chemin d'un `Arc<Vec<f32>>` depuis `method_play` jusqu'à `mix_into`. Réponds :

- Qui possède le dernier `Arc` quand un son finit de jouer ?
- Dans quel thread le `Vec` est-il libéré ?
- Pourquoi est-ce dangereux pour un buffer de 30 Mo ?

Ensuite, cherche des stratégies connues pour libérer la mémoire hors du thread audio. Par exemple : un deuxième ring buffer de retour vers un thread de nettoyage, ou garder une copie de l'`Arc` côté interpréteur.

### 4.3 L'opérateur `??` ne fait rien

Lis `eval_error_propagate`. Écris un programme où `??` devrait changer le comportement, et montre qu'il ne le change pas. Que faudrait-il dans `Value` pour que `??` et `.expect()` aient un sens (par exemple une variante `Result` ou `Error`) ?

### 4.4 Les effets ne font rien

`reverb()` et `delay()` valident leurs arguments puis renvoient le son tel quel. Pourtant, `src/effects/builtin.rs` contient un `ReverbEffect` complet. Fais la liste de ce qui manque pour qu'un effet s'entende vraiment. Pense à : où l'effet vit (interpréteur ou thread audio), comment on lui envoie ses paramètres, et qui alloue ses buffers internes.

### 4.5 Deux runtimes

`src/runtime/engine.rs` (`DoniRuntime`, avec un thread I/O) et `src/runtime/playback.rs` (`PlaybackSink`) branchent tous les deux l'interpréteur sur l'audio. La CLI utilise lequel ? Lequel est du code mort ? Rédige une proposition de 10 lignes : on garde lequel, et pourquoi ?

### 4.6 Petites anomalies

Pour chacune, dis si c'est un bug, une dette ou un choix acceptable :

- `Lexer::tokenize` retourne `self.tokens.clone()`.
- Le parser retire les guillemets d'une chaîne avec `raw[1..raw.len() - 1]`, sans gérer `\"` ni `\n`.
- Les symboles C++ chargés s'appellent `doni_effect_create`, alors que `CLAUDE.md` parle de `create()`.
- `NEXT_SAMPLE_ID` est un `static` global partagé par tous les interpréteurs, y compris dans les tests.
- `AudioEngine::new()` crée un `Consumer` et le jette tout de suite. Que se passe-t-il si on appelle `send()` 1025 fois avant `start()` ?

---

## Niveau 5 : les choix d'architecture et leurs alternatives

But : comprendre pourquoi le code a cette forme, et ce qu'on aurait pu faire autrement. Pour chaque question, écris une demi-page : le choix actuel, au moins une alternative, et ce que chaque option coûte. Il n'y a pas de bonne réponse unique.

### 5.1 Tree-walking ou bytecode

L'interpréteur parcourt l'AST directement. L'alternative est de compiler en bytecode pour une petite VM. Quand le bytecode vaut-il le coup ? Pour un langage de scripts audio où le code utilisateur ne tourne jamais dans le callback, la vitesse de l'interpréteur compte-t-elle ?

### 5.2 Parser à la main ou générateur

Le parser est écrit à la main, en descente récursive. Les alternatives sont `pest`, `lalrpop`, `chumsky`, ou réutiliser la grammaire tree-sitter qui existe déjà dans `tree-sitter-doni/`. Compare : qualité des messages d'erreur, effort quand la syntaxe change, et nombre de grammaires à maintenir (aujourd'hui : parser Rust + tree-sitter).

### 5.3 Les trois blocs fixes

Un programme a la forme `constructor` / `meta` / `realtime`, exécutés dans un ordre fixe. Quels avantages pour un langage de live mixing ? Quelles limites dès qu'on veut réagir dans le temps (déclencher un son à la mesure 8, rejouer un bloc) ? Imagine deux alternatives, par exemple des événements planifiés (`at 8 bars { ... }`) ou un modèle de patterns comme les live-coding (TidalCycles, Strudel).

### 5.4 `CommandSink` : un trait à deux implémentations

Pourquoi l'interpréteur ne connaît-il pas `AudioEngine` directement ? Qu'est-ce que `VecSink` permet de tester ? Une autre option serait que l'interpréteur retourne un `Vec<AudioCommand>` à la fin. Qu'est-ce qu'on perdrait en live ?

### 5.5 Typage dynamique ou statique

Aujourd'hui, `sound x = 3;` échoue à l'exécution. Les types déclarés (`sound`, `skit`, `vector<double>`) permettraient une passe de vérification entre le parser et l'interpréteur. Où placerais-tu ce module ? Qu'est-ce que le LSP y gagnerait ?

### 5.6 Les effets : où les exécuter

Trois options :

1. Traiter le buffer entier côté interpréteur avant `play()` (offline).
2. Chaîner les effets dans le callback, source par source (temps réel).
3. Utiliser des bus d'effets partagés (send/return, comme une table de mixage).

Pour chacune, réponds : peut-on changer un paramètre pendant que le son joue ? Qui alloue ? Quel est le coût CPU dans le callback ? Que deviennent les plugins C++, qui doivent eux aussi respecter les règles temps réel ?

### 5.7 Le chargement des fichiers bloque

Dans le chemin de la CLI, `load()` décode le MP3 sur le thread de l'interpréteur. Pour un script lancé une fois, ce n'est pas grave. Pour un REPL live, que se passe-t-il pendant le décodage ? Comment `DoniRuntime::load_sample_async` règle-t-il le problème, et que faudrait-il changer dans `Value` pour représenter un son « en cours de chargement » ?

---

## Niveau 6 : maintenance

But : les gestes qui reviennent souvent.

### 6.1 Lire les tests comme une spécification

Ouvre `tests/integration_test.rs` et `tests/e2e_test.rs`. Pour chaque module de `src/`, note s'il a des tests unitaires, des tests d'intégration, ou rien. Trouve le module le moins testé par rapport à son risque.

### 6.2 Casser exprès

Fais chacune de ces modifications, une à la fois. Lance `cargo test` et note quels tests échouent. Si aucun test n'échoue, écris celui qui aurait dû échouer.

- Dans `mix_into`, retire le `clamp(-1.0, 1.0)`.
- Dans `Interpreter::run`, inverse `meta` et `realtime`.
- Dans `Environment::get`, cherche dans les scopes de l'extérieur vers l'intérieur (retire le `.rev()`).
- Dans le lexer, ne passe plus à la ligne suivante sur `'\n'`.

### 6.3 Brancher le REPL

`src/repl/session.rs` existe, mais `main.rs` affiche « REPL not yet available ». Branche-le. Questions :

- Le REPL utilise `VecSink`, donc il ne joue aucun son. Comment le faire jouer ?
- Une ligne tapée dans le REPL n'est pas un programme complet avec des blocs. Comment le parser doit-il la traiter ?
- Les variables doivent survivre d'une ligne à l'autre. Qu'est-ce qui le garantit aujourd'hui ?

### 6.4 Écrire un plugin C++

Lis `docs/effects-guide.md` et `src/effects/plugin.rs`. Écris un plugin « bitcrusher » minimal en C++, compile-le en `.so`, mets-le dans `~/.doni/plugins/`, puis vérifie que `PluginLoader::discover` le trouve. Ensuite, explique ce que fait chaque `unsafe` de `plugin.rs`, et ce qui arrive si le `.so` est déchargé alors qu'un `EffectPlugin` existe encore.

### 6.5 Le cycle complet

Choisis une correction du niveau 4. Fais-la en suivant les règles du projet : issue, branche, PR, tests, clippy, fmt. Relis ton diff comme si tu étais quelqu'un d'autre.

---

## Solutions et indices

<details>
<summary>1.2 Tokens</summary>

1. `sound`, `drake`, `=`, `load`, `(`, chaîne, `)`, `;` : 8 tokens.
2. `TokenKind::keyword_from_str` dans `src/lexer/token.rs`. `load` y est déclaré mot-clé, donc `identifier()` produit `TokenKind::Load`. Le parser le traite à part dans `parse_load_call`, qui accepte aussi la forme `load "fichier"` et `load::(...)`.
3. `start`, `end`, `line`, `column`. Les erreurs du parser et de l'interpréteur l'utilisent pour afficher la position, et le LSP s'en sert pour placer les diagnostics.
</details>

<details>
<summary>1.3 AST</summary>

1. `MethodCall { object: ErrorPropagate(FunctionCall load), method: "expect" }`. Le `.expect` est le parent, `??` est au milieu et `load` est la feuille. La boucle de `parse_expr` enveloppe l'expression à gauche à chaque `??` ou `.`.
2. `parse_println` lit une liste d'expressions séparées par `<<`. Comme il n'y a pas d'opérateurs dans les expressions, il n'y a aucune ambiguïté à gérer. C'est simple, mais il faudra le revoir si un vrai `<<` (décalage de bits) arrive.
</details>

<details>
<summary>1.4 Ordre</summary>

Toujours constructor, puis meta, puis realtime. Le parser range chaque bloc dans un champ fixe de `Program`, et `Interpreter::run` les exécute dans l'ordre des `if let`. L'ordre dans le fichier est perdu.
</details>

<details>
<summary>1.5 Utilisateurs du lexer/parser</summary>

`main.rs` (run, dump), `formatter` (lexer seulement, et il re-tokenize sa sortie pour vérifier qu'elle est stable), `lsp/server.rs` (lexer + parser pour les diagnostics), `repl`, `runtime/engine.rs`. Changer la grammaire touche aussi la grammaire tree-sitter séparée, qui n'utilise pas ce code.
</details>

<details>
<summary>Niveau 2</summary>

- `42` : affiche `42`.
- `x` : erreur de l'interpréteur, `undefined variable 'x'`.
- Chaîne non fermée : erreur du lexer, `unterminated string` (E004).
- `sound s = 3` : erreur de l'interpréteur, `cannot assign Int to Sound variable 's'`, sans code E003.
- `abs(-2.5)` : regarde comment le lexer traite `-` quand il n'est pas suivi de `>`. Le lexer refuse `-` seul : `unexpected character '-'`. Il n'existe donc aucun nombre négatif littéral.
- `x.play()` : erreur de l'interpréteur, `undefined variable`.
- Deux constructor : erreur du parser E008.
- `1 + 1` : erreur du lexer sur `+`, qui n'est pas un caractère connu.

Les erreurs d'exécution passent par `runtime_error` sans `ErrorCode` : la cohérence des codes s'arrête au parser.
</details>

<details>
<summary>3.2 isMono</summary>

Le parser produit déjà `MethodCall` pour n'importe quel nom après `.` : le nom de méthode n'est pas un mot réservé. Tout le dispatch se fait dans l'interpréteur. La liste des méthodes existe au moins deux fois (eval.rs et lsp/completions.rs). Un module qui centralise les méthodes (nom, nombre d'arguments, documentation) éviterait cette duplication : c'est le principe des deep modules du `CLAUDE.md`.
</details>

<details>
<summary>3.3 pan</summary>

`SetVolume` cherche la source dans `self.sources`. Si `play()` n'a pas encore été reçu, aucune source n'existe et la commande est ignorée. Dans `hello.doni` et `demo.doni`, `gain()` est appelé avant `play()` : le gain est donc perdu en silence. Correction possible : stocker volume et pan dans `Value::Sound`, et les envoyer avec `Play`.
</details>

<details>
<summary>3.4 Affectation</summary>

Il faut deux tokens de lookahead : `Identifier` suivi de `Equals`. `assign` doit chercher la variable dans tous les scopes, de l'intérieur vers l'extérieur, et la modifier là où elle se trouve. `define` crée toujours dans le scope courant, ce qui créerait une variable masquée dans une boucle `for`.
</details>

<details>
<summary>3.5 Chemins relatifs</summary>

`eval_load` appelle `SampleLoader::load(Path::new(&path_str))`. Le chemin est donc relatif au dossier courant du process. `eval_function_call` passe `None` comme `base_dir` à la stdlib. Correction : stocker le dossier du script dans l'`Interpreter`, et joindre les chemins relatifs à ce dossier.
</details>

<details>
<summary>4.1 et 4.2 play() et Arc</summary>

`SampleDataArc::data_arc` fait `Arc::new(self.data.clone())` : une copie complète du `Vec<f32>` à chaque `play()`. 180 s × 44 100 × 2 canaux × 4 octets ≈ 63 Mo par appel.

Comme cet `Arc` est neuf, le thread audio en possède la seule référence. Quand le son finit, `retain_mut` retourne `false` et la source est détruite dans le callback : `free()` de 63 Mo sur le thread temps réel. `Stop` et `StopAll` font pareil. Le risque : l'allocateur peut prendre un lock ou rendre des pages au système, ce qui provoque des glitches audio.

Corrections : stocker `data` dans `Sample` sous forme d'`Arc<[f32]>` et le cloner (copie du pointeur seulement), et faire en sorte que l'interpréteur garde une référence. Ou renvoyer les sources mortes par un ring buffer de retour vers un thread qui les libère.
</details>

<details>
<summary>4.3 ??</summary>

`eval_error_propagate` évalue l'expression interne et la retourne. Si `load` échoue, l'erreur Rust (`?`) arrête déjà tout le programme avant que `??` n'agisse. `.expect()` ne peut donc jamais voir d'erreur. Pour que ces opérateurs servent, il faut une valeur d'erreur dans le langage (`Value::Error(DoniError)`), que `load` retourne au lieu d'échouer.
</details>

<details>
<summary>4.5 Deux runtimes</summary>

La CLI utilise `PlaybackSink`. `DoniRuntime` n'est utilisé nulle part dans le binaire, mais il contient le seul thread I/O, celui que décrit le modèle à 3 threads du `CLAUDE.md`. Une piste : garder `PlaybackSink` comme sink, et déplacer le worker I/O dans un module `sample` qui expose un chargement asynchrone.
</details>

<details>
<summary>4.6 Anomalies</summary>

- `clone()` des tokens : dette mineure. `std::mem::take(&mut self.tokens)` suffit.
- Pas d'échappement dans les chaînes : bug latent. Un chemin contenant `"` est impossible à écrire.
- `doni_effect_create` contre `create()` : documentation désynchronisée. Le préfixe est le meilleur choix (il évite les collisions de symboles), donc corrige le `CLAUDE.md`.
- `NEXT_SAMPLE_ID` global : acceptable, car les IDs restent uniques. Les tests ne peuvent pas compter sur une valeur précise.
- 1025 `send()` avant `start()` : le ring buffer (capacité 1024) est plein, car personne ne le vide. `send` retourne `audio command buffer full`. `start()` recrée ensuite un buffer neuf, donc les 1024 premières commandes sont perdues sans message.
</details>

<details>
<summary>6.2 Casser exprès</summary>

Le test `mixer_mix_clamps_output` doit attraper le clamp. Pour l'inversion meta/realtime, regarde s'il existe un test sur l'ordre : sinon, écris-le. Pour `.rev()`, il faut un test de masquage (même nom dans deux scopes). Pour le `'\n'`, les tests sur les numéros de ligne des erreurs doivent échouer.
</details>
