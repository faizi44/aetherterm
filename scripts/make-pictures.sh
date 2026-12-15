#!/bin/sh
# Takes the README's pictures: assets/screenshot-*.png and assets/banner.png.
# The application draws a made-up project in a home directory of its own.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
home=$work/home
project=$home/orbit
mkdir -p "$project/src" "$home/bin"

cat > "$home/.zshrc" <<'RC'
PS1='%F{cyan}❯%f '
export PATH="$HOME/bin:/usr/bin:/bin"
export GIT_PAGER=cat GIT_CONFIG_GLOBAL="$HOME/gitconfig"
RC
cat > "$home/gitconfig" <<'CONFIG'
[user]
name = Ada
email = ada@example.com
[color]
ui = always
[init]
defaultBranch = main
CONFIG
# Lines of code per crate of this very repository, as a bar chart.
wc -l "$root"/crates/*/src/*.rs | awk '$2 ~ /crates/ { split($2, p, "/crates/aether-"); sub("/.*", "", p[2]); n[p[2]] += $1 }
  END { for (c in n) print n[c], c }' | sort -rn | head -11 > "$home/sizes"
cat > "$home/bin/sizes" <<'SIZES'
#!/bin/sh
awk 'BEGIN { split("▏ ▎ ▍ ▌ ▋ ▊ ▉", part, " ") }
NR == 1 { max = $1 }
{ w = $1 / max * 24; bar = ""; for (i = 0; i < int(w); i++) bar = bar "█"
  bar = bar part[int((w - int(w)) * 7) + 1]
  printf "\033[90m%9s\033[0m \033[38;2;%d;%d;%dm%s\033[0m %d\n", $2, 94 + NR * 12, 214 - NR * 9, 226, bar, $1 }' "$HOME/sizes"
SIZES
chmod +x "$home/bin/sizes"

export GIT_CONFIG_GLOBAL="$home/gitconfig" GIT_CONFIG_SYSTEM=/dev/null
cd "$project"
git init -q
commit() {
  GIT_AUTHOR_DATE="$1" GIT_COMMITTER_DATE="$1" git commit -qam "$2"
}
cat > src/main.rs <<'RUST'
mod flight;

use flight::{Burn, Orbit};

fn plan(orbit: &Orbit, target: f64) -> Vec<Burn> {
    let mut burns = Vec::new();
    if orbit.height != target {
        burns.push(Burn::raise(orbit, target));
    }
    burns
}

fn main() {
    let orbit = Orbit::circular(420.0);
    for burn in plan(&orbit, 550.0) {
        println!("{burn}");
    }
}
RUST
printf 'target\n' > .gitignore
printf '# Orbit\n\nPlans burns for small satellites.\n' > README.md
git add . && commit 2026-03-01T09:00:00 "First light"
echo 'pub struct Orbit;' > src/flight.rs && git add . && commit 2026-03-02T09:00:00 "Add flight model"
git switch -qc drag
echo '// drag' >> src/flight.rs && commit 2026-03-03T09:00:00 "Account for drag below 500 km"
git switch -q main
echo 'Usage: orbit HEIGHT' >> README.md && commit 2026-03-04T09:00:00 "Describe the command line"
GIT_COMMITTER_DATE=2026-03-05T09:00:00 GIT_AUTHOR_DATE=2026-03-05T09:00:00 git merge -q --no-edit -m "Merge drag" drag
git tag v0.1.0
git switch -qc telemetry
echo '// telemetry' >> src/flight.rs && commit 2026-03-06T09:00:00 "Read telemetry over serial"
git switch -q main
echo 'MIT licensed.' >> README.md && commit 2026-03-07T09:00:00 "Choose a licence"
cat > src/main.rs <<'RUST'
mod flight;

use flight::{Burn, Orbit, Tank};

/// Cheapest burns that reach the target, or `None` without enough fuel.
fn plan(orbit: &Orbit, target: f64, tank: &Tank) -> Option<Vec<Burn>> {
    let mut burns = Vec::new();
    let mut fuel = tank.fuel;
    while orbit.height != target && burns.len() <= 8 {
        let burn = Burn::raise(orbit, target);
        fuel -= burn.fuel();
        if fuel < 0.0 { return None; }
        burns.push(burn);
    }
    Some(burns)
}

fn main() {
    let (orbit, tank) = (Orbit::circular(420.0), Tank::full());
    match plan(&orbit, 550.0, &tank) {
        Some(burns) => burns.iter().for_each(|b| println!("{b}")),
        None => eprintln!("not enough fuel"),
    }
}
RUST

cat > "$work/config.toml" <<'CONFIG'
[window]
columns = 132
rows = 36
CONFIG
cd "$root"
program=${1:-dist/AetherTerm.app/Contents/MacOS/aetherterm}
env -u ZDOTDIR -u XDG_CONFIG_HOME -u XDG_DATA_HOME HOME="$home" AETHER_SMOKE=pictures \
  "$program" --config "$work/config.toml" --directory "$project" --smoke-test "$work"
swift scripts/make-pictures.swift "$work"
