//! Moteur de mapping : transforme les entrées des manettes en consignes par canal.
//!
//! Le moteur est purement logique (aucune entrée/sortie) : le démon lui
//! transmet les événements normalisés et lit les consignes à chaque cycle.
//! Les consignes sont des valeurs -1.0..1.0 (moteurs, servos) ou 0.0..1.0
//! (lumières), déjà bridées et inversées selon la configuration.

use crate::catalog::ChannelKind;
use crate::config::{Action, Binding, ChannelRef, Creation, Curve, EmergencyStop, InputRef, Mode, Range};
use crate::controls::{self, ControlKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// Événement signalé au démon (journal, vibration, pas à pas…).
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    ProfileChanged(String),
    StopAll,
    SequenceStarted(String),
    SequenceFinished(String),
    /// Faire tourner un moteur pas à pas d'un certain angle.
    StepperMove {
        channel: ChannelRef,
        degrees: i32,
    },
}

#[derive(Debug, Clone)]
enum Behaviour {
    Button {
        value: f32,
    },
    Toggle {
        value: f32,
    },
    Axis {
        range: Range,
        invert: bool,
        deadzone: f32,
        curve: Curve,
        max: f32,
    },
    /// Accumulateur par canal (crans de train, luminosité…).
    Accum {
        delta: f32,
    },
    Action {
        action: Action,
        arg: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct Compiled {
    input: InputRef,
    targets: Vec<ChannelRef>,
    behaviour: Behaviour,
    /// Clé stable (survit aux changements de profil) pour l'état des bascules.
    key: String,
}

struct RunningSequence {
    name: String,
    start: Instant,
}

pub struct Engine {
    creation: Creation,
    profiles: Vec<String>,
    active: usize,
    bindings: Vec<Compiled>,
    profile_max: f32,
    channels: BTreeMap<ChannelRef, ChannelKind>,
    channel_max: BTreeMap<ChannelRef, (f32, bool)>,
    /// Valeur courante de chaque commande, par manette.
    inputs: HashMap<(String, String), f32>,
    toggles: HashMap<String, bool>,
    accum: BTreeMap<ChannelRef, f32>,
    switch_next: Option<InputRef>,
    switch_prev: Option<InputRef>,
    emergency: Option<(String, Duration)>,
    /// Manette → instant d'appui sur la commande d'arrêt d'urgence.
    emergency_held: HashMap<String, Instant>,
    sequences: Vec<RunningSequence>,
}

fn pct(v: Option<f32>, default: f32) -> f32 {
    v.unwrap_or(default) / 100.0
}

fn compile(b: &Binding) -> Option<Compiled> {
    let input = InputRef::parse(&b.input)?;
    let targets: Vec<ChannelRef> = b
        .target
        .list()
        .into_iter()
        .filter_map(ChannelRef::parse)
        .collect();
    let behaviour = if let Some(action) = b.action {
        let arg = match action {
            Action::Profile => b.profile.clone(),
            Action::Sequence | Action::SequenceStop => b.sequence.clone(),
            _ => None,
        };
        Behaviour::Action { action, arg }
    } else {
        let kind = controls::kind(&input.control);
        let mode = b.mode.unwrap_or(match kind {
            ControlKind::Button => Mode::Button,
            _ => Mode::Axis,
        });
        let sign = if b.invert { -1.0 } else { 1.0 };
        match mode {
            Mode::Button => Behaviour::Button {
                value: sign * pct(b.value, 100.0),
            },
            Mode::Toggle => Behaviour::Toggle {
                value: sign * pct(b.value, 100.0),
            },
            Mode::Axis => Behaviour::Axis {
                range: b.range.unwrap_or_default(),
                invert: b.invert,
                deadzone: pct(b.deadzone, if kind == ControlKind::Stick { 8.0 } else { 2.0 }),
                curve: b.curve.unwrap_or_default(),
                max: pct(b.max, 100.0),
            },
            Mode::TrainStep => {
                let steps = b.steps.unwrap_or(5).max(1) as f32;
                Behaviour::Accum {
                    delta: sign * b.step.unwrap_or(1.0) / steps,
                }
            }
            Mode::Step => Behaviour::Accum {
                delta: sign * pct(b.step, 10.0),
            },
        }
    };
    let key = format!("{}>{}", b.input, b.target.list().join(","));
    Some(Compiled {
        input,
        targets,
        behaviour,
        key,
    })
}

/// Applique plage, zone morte, courbe, bride et inversion à un axe.
pub fn shape_axis(v: f32, range: Range, deadzone: f32, curve: Curve, max: f32, invert: bool) -> f32 {
    let v = match range {
        Range::Full => v,
        Range::Positive => v.max(0.0),
        Range::Negative => (-v).max(0.0),
    };
    let a = v.abs();
    if a <= deadzone {
        return 0.0;
    }
    let a = ((a - deadzone) / (1.0 - deadzone).max(1e-6)).min(1.0);
    let a = match curve {
        Curve::Linear => a,
        Curve::Exponential => a * a,
        Curve::Logarithmic => a.sqrt(),
    };
    let out = v.signum() * a * max;
    if invert { -out } else { out }
}

impl Engine {
    /// Prépare le moteur pour une création. `profile` : profil de départ
    /// (sinon celui marqué `default`).
    pub fn new(creation: Creation, emergency: Option<&EmergencyStop>, profile: Option<&str>) -> Engine {
        let profiles: Vec<String> = creation.profiles.keys().cloned().collect();
        let start = profile
            .filter(|p| creation.profiles.contains_key(*p))
            .or(creation.default_profile())
            .and_then(|p| profiles.iter().position(|n| n == p))
            .unwrap_or(0);

        let mut channels = BTreeMap::new();
        let mut channel_max = BTreeMap::new();
        let mut add = |c: ChannelRef, creation: &Creation| {
            if let Some((_, cfg)) = creation.channel(&c) {
                channel_max.insert(c.clone(), (pct(cfg.max, 100.0), cfg.invert));
                channels.insert(c, cfg.kind);
            }
        };
        for (hub, h) in &creation.hubs {
            for port in h.channels.keys() {
                add(
                    ChannelRef {
                        hub: hub.clone(),
                        port: port.to_uppercase(),
                    },
                    &creation,
                );
            }
        }
        for p in creation.profiles.values() {
            for b in &p.bindings {
                for t in b.target.list() {
                    if let Some(c) = ChannelRef::parse(t) {
                        add(c, &creation);
                    }
                }
            }
        }
        for s in creation.sequences.values() {
            for st in &s.steps {
                for t in st.target.list() {
                    if let Some(c) = ChannelRef::parse(t) {
                        add(c, &creation);
                    }
                }
            }
        }

        let mut e = Engine {
            switch_next: creation.profile_switch.next.as_deref().and_then(InputRef::parse),
            switch_prev: creation.profile_switch.prev.as_deref().and_then(InputRef::parse),
            emergency: emergency.map(|e| (e.input.clone(), Duration::from_millis(e.hold_ms))),
            creation,
            profiles,
            active: start,
            bindings: vec![],
            profile_max: 1.0,
            channels,
            channel_max,
            inputs: HashMap::new(),
            toggles: HashMap::new(),
            accum: BTreeMap::new(),
            emergency_held: HashMap::new(),
            sequences: vec![],
        };
        e.load_profile();
        e
    }

    fn load_profile(&mut self) {
        let Some(name) = self.profiles.get(self.active).cloned() else {
            self.bindings.clear();
            return;
        };
        self.bindings = self
            .creation
            .resolved_bindings(&name)
            .unwrap_or_default()
            .iter()
            .filter_map(compile)
            .collect();
        self.profile_max = self.creation.profile_max(&name) / 100.0;
    }

    pub fn creation(&self) -> &Creation {
        &self.creation
    }

    pub fn active_profile(&self) -> Option<&str> {
        self.profiles.get(self.active).map(String::as_str)
    }

    /// Canaux pilotés par la création.
    pub fn channels(&self) -> impl Iterator<Item = (&ChannelRef, ChannelKind)> {
        self.channels.iter().map(|(c, k)| (c, *k))
    }

    pub fn set_profile(&mut self, name: &str) -> Option<Effect> {
        let idx = self.profiles.iter().position(|p| p == name)?;
        if idx == self.active {
            return None;
        }
        self.active = idx;
        self.load_profile();
        Some(Effect::ProfileChanged(name.to_string()))
    }

    fn cycle_profile(&mut self, delta: isize) -> Option<Effect> {
        let n = self.profiles.len() as isize;
        if n < 2 {
            return None;
        }
        let idx = (self.active as isize + delta).rem_euclid(n) as usize;
        let name = self.profiles[idx].clone();
        self.set_profile(&name)
    }

    fn held(&self, alias: &str, control: &str) -> bool {
        self.inputs
            .get(&(alias.to_string(), control.to_string()))
            .copied()
            .unwrap_or(0.0)
            > 0.5
    }

    fn modifiers_held(&self, alias: &str, i: &InputRef) -> bool {
        i.modifiers.iter().all(|m| self.held(alias, m))
    }

    /// Valeur courante d'une entrée (la plus forte parmi les manettes concernées).
    fn input_value(&self, i: &InputRef) -> f32 {
        let mut best = 0.0f32;
        for ((alias, control), v) in &self.inputs {
            if *control == i.control
                && i.matches_controller(alias)
                && self.modifiers_held(alias, i)
                && v.abs() > best.abs()
            {
                best = *v;
            }
        }
        best
    }

    /// Traite un événement d'entrée normalisé.
    pub fn input(&mut self, alias: &str, control: &str, value: f32, now: Instant) -> Vec<Effect> {
        let key = (alias.to_string(), control.to_string());
        let prev = self.inputs.get(&key).copied().unwrap_or(0.0);
        if value == 0.0 {
            self.inputs.remove(&key);
        } else {
            self.inputs.insert(key, value);
        }
        let pressed = prev <= 0.5 && value > 0.5;
        let mut effects = vec![];

        // Arrêt d'urgence : maintien de la commande seule.
        if let Some((ec, _)) = &self.emergency {
            if control == ec {
                if pressed {
                    self.emergency_held.insert(alias.to_string(), now);
                } else if value <= 0.5 {
                    self.emergency_held.remove(alias);
                }
            } else if pressed {
                // Une autre commande pendant le maintien (ex. Guide+croix) : ce
                // n'est pas un arrêt d'urgence.
                self.emergency_held.remove(alias);
            }
        }

        if !pressed {
            return effects;
        }

        // Associations sur front montant. Si une combinaison avec
        // modificateurs correspond, les associations simples sur la même
        // commande sont ignorées.
        let matches = |i: &InputRef| i.control == control && i.matches_controller(alias);
        let chord_hit = self
            .bindings
            .iter()
            .map(|b| &b.input)
            .chain(self.switch_next.iter())
            .chain(self.switch_prev.iter())
            .any(|i| matches(i) && !i.modifiers.is_empty() && self.modifiers_held(alias, i));

        if let Some(i) = &self.switch_next
            && matches(i)
            && self.modifiers_held(alias, i)
        {
            effects.extend(self.cycle_profile(1));
            return effects;
        }
        if let Some(i) = &self.switch_prev
            && matches(i)
            && self.modifiers_held(alias, i)
        {
            effects.extend(self.cycle_profile(-1));
            return effects;
        }

        let hits: Vec<Compiled> = self
            .bindings
            .iter()
            .filter(|b| matches(&b.input) && self.modifiers_held(alias, &b.input))
            .filter(|b| !chord_hit || !b.input.modifiers.is_empty())
            .cloned()
            .collect();
        for b in hits {
            match &b.behaviour {
                Behaviour::Toggle { .. } => {
                    let t = self.toggles.entry(b.key.clone()).or_insert(false);
                    *t = !*t;
                }
                Behaviour::Accum { delta } => {
                    for c in &b.targets {
                        let (lo, hi) = self.bounds(c);
                        let a = self.accum.entry(c.clone()).or_insert(0.0);
                        // Arrondi pour que 5 crans de 0,2 retombent pile sur 0.
                        *a = ((*a + delta) * 1000.0).round() / 1000.0;
                        *a = a.clamp(lo, hi);
                    }
                }
                Behaviour::Button { value } => {
                    for c in &b.targets {
                        if self.channels.get(c) == Some(&ChannelKind::Stepper) {
                            let angle = self
                                .creation
                                .channel(c)
                                .and_then(|(_, cfg)| cfg.step_angle)
                                .unwrap_or(90) as f32;
                            effects.push(Effect::StepperMove {
                                channel: c.clone(),
                                degrees: (angle * value).round() as i32,
                            });
                        }
                    }
                }
                Behaviour::Axis { .. } => {}
                Behaviour::Action { action, arg } => match action {
                    Action::Stop => self.stop(&b.targets),
                    Action::StopAll => {
                        self.stop_all();
                        effects.push(Effect::StopAll);
                    }
                    Action::ProfileNext => effects.extend(self.cycle_profile(1)),
                    Action::ProfilePrev => effects.extend(self.cycle_profile(-1)),
                    Action::Profile => {
                        if let Some(p) = arg {
                            effects.extend(self.set_profile(p));
                        }
                    }
                    Action::Sequence => {
                        if let Some(s) = arg {
                            effects.extend(self.start_sequence(s, now));
                        }
                    }
                    Action::SequenceStop => self.stop_sequences(arg.as_deref()),
                },
            }
        }
        effects
    }

    fn bounds(&self, c: &ChannelRef) -> (f32, f32) {
        match self.channels.get(c) {
            Some(ChannelKind::Light) => (0.0, 1.0),
            _ => (-1.0, 1.0),
        }
    }

    /// Arrête des canaux : crans à zéro, bascules éteintes.
    pub fn stop(&mut self, targets: &[ChannelRef]) {
        for c in targets {
            self.accum.remove(c);
        }
        for b in &self.bindings {
            if b.targets.iter().any(|t| targets.contains(t)) {
                self.toggles.remove(&b.key);
            }
        }
        self.sequences.retain(|s| {
            let seq = self.creation.sequences.get(&s.name);
            !seq.is_some_and(|q| {
                q.steps.iter().any(|st| {
                    st.target
                        .list()
                        .iter()
                        .filter_map(|t| ChannelRef::parse(t))
                        .any(|t| targets.contains(&t))
                })
            })
        });
    }

    /// Arrête tout (arrêt d'urgence, bouton stop général).
    pub fn stop_all(&mut self) {
        self.accum.clear();
        self.toggles.clear();
        self.sequences.clear();
    }

    /// Une manette a disparu : on oublie ses entrées et on arrête les canaux
    /// qu'elle pilotait.
    pub fn controller_lost(&mut self, alias: &str) {
        self.inputs.retain(|(a, _), _| a != alias);
        self.emergency_held.remove(alias);
        let targets: Vec<ChannelRef> = self
            .bindings
            .iter()
            .filter(|b| b.input.matches_controller(alias))
            .flat_map(|b| b.targets.clone())
            .collect();
        self.stop(&targets);
    }

    pub fn start_sequence(&mut self, name: &str, now: Instant) -> Option<Effect> {
        let seq = self.creation.sequences.get(name)?;
        if seq.steps.is_empty() {
            return None;
        }
        self.sequences.retain(|s| s.name != name);
        self.sequences.push(RunningSequence {
            name: name.to_string(),
            start: now,
        });
        Some(Effect::SequenceStarted(name.to_string()))
    }

    pub fn stop_sequences(&mut self, name: Option<&str>) {
        match name {
            Some(n) => self.sequences.retain(|s| s.name != n),
            None => self.sequences.clear(),
        }
    }

    pub fn running_sequences(&self) -> Vec<String> {
        self.sequences.iter().map(|s| s.name.clone()).collect()
    }

    /// À appeler à chaque cycle : arrêt d'urgence maintenu, fin des séquences.
    pub fn tick(&mut self, now: Instant) -> Vec<Effect> {
        let mut effects = vec![];
        if let Some((_, hold)) = &self.emergency {
            let fired: Vec<String> = self
                .emergency_held
                .iter()
                .filter(|(_, t)| now.duration_since(**t) >= *hold)
                .map(|(a, _)| a.clone())
                .collect();
            if !fired.is_empty() {
                for a in fired {
                    self.emergency_held.remove(&a);
                }
                self.stop_all();
                effects.push(Effect::StopAll);
            }
        }
        let creation = &self.creation;
        self.sequences.retain(|s| {
            let Some(seq) = creation.sequences.get(&s.name) else {
                return false;
            };
            let total: u64 = seq.steps.iter().map(|st| st.duration_ms).sum();
            let done = !seq.repeat && now.duration_since(s.start).as_millis() as u64 >= total;
            if done {
                effects.push(Effect::SequenceFinished(s.name.clone()));
            }
            !done
        });
        effects
    }

    /// Consignes finales de chaque canal.
    pub fn outputs(&self, now: Instant) -> BTreeMap<ChannelRef, f32> {
        let mut sum: BTreeMap<ChannelRef, f32> = self
            .channels
            .keys()
            .map(|c| (c.clone(), self.accum.get(c).copied().unwrap_or(0.0)))
            .collect();

        for b in &self.bindings {
            let contrib = match &b.behaviour {
                Behaviour::Button { value } => {
                    if self.input_value(&b.input) > 0.5 {
                        *value
                    } else {
                        0.0
                    }
                }
                Behaviour::Toggle { value } => {
                    if self.toggles.get(&b.key).copied().unwrap_or(false) {
                        *value
                    } else {
                        0.0
                    }
                }
                Behaviour::Axis {
                    range,
                    invert,
                    deadzone,
                    curve,
                    max,
                } => shape_axis(
                    self.input_value(&b.input),
                    *range,
                    *deadzone,
                    *curve,
                    *max,
                    *invert,
                ),
                _ => 0.0,
            };
            if contrib != 0.0 {
                for c in &b.targets {
                    if self.channels.get(c) == Some(&ChannelKind::Stepper) {
                        continue; // piloté par événements
                    }
                    if let Some(s) = sum.get_mut(c) {
                        *s += contrib;
                    }
                }
            }
        }

        for s in &self.sequences {
            let Some(seq) = self.creation.sequences.get(&s.name) else {
                continue;
            };
            let total: u64 = seq.steps.iter().map(|st| st.duration_ms).sum::<u64>().max(1);
            let mut t = now.duration_since(s.start).as_millis() as u64;
            if seq.repeat {
                t %= total;
            }
            let mut acc = 0;
            for st in &seq.steps {
                acc += st.duration_ms;
                if t < acc {
                    for target in st.target.list() {
                        if let Some(c) = ChannelRef::parse(target)
                            && let Some(v) = sum.get_mut(&c)
                        {
                            *v += st.value / 100.0;
                        }
                    }
                    break;
                }
            }
        }

        for (c, v) in sum.iter_mut() {
            let (lo, hi) = self.bounds(c);
            let (cmax, invert) = self.channel_max.get(c).copied().unwrap_or((1.0, false));
            let mut x = v.clamp(lo, hi) * cmax * self.profile_max;
            if invert && lo < 0.0 {
                x = -x;
            }
            // Évite le bruit de flottants (et les envois inutiles).
            *v = (x * 1000.0).round() / 1000.0;
        }
        sum
    }

    /// Commandes de manettes utilisées par le profil actif.
    pub fn used_inputs(&self) -> BTreeSet<String> {
        self.bindings.iter().map(|b| b.input.to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Sequence, SequenceStep, Targets, parse_creation};

    const TRAIN: &str = include_str!("../../../examples/train.toml");

    fn engine() -> Engine {
        let c = parse_creation(TRAIN).unwrap();
        Engine::new(
            c,
            Some(&EmergencyStop {
                input: "Guide".into(),
                hold_ms: 1000,
            }),
            None,
        )
    }

    fn a() -> ChannelRef {
        ChannelRef::parse("loco:A").unwrap()
    }
    fn b() -> ChannelRef {
        ChannelRef::parse("loco:B").unwrap()
    }

    fn press(e: &mut Engine, c: &str, t: Instant) -> Vec<Effect> {
        let mut fx = e.input("pad1", c, 1.0, t);
        fx.extend(e.input("pad1", c, 0.0, t));
        fx
    }

    #[test]
    fn crans_de_train() {
        let mut e = engine();
        let t = Instant::now();
        press(&mut e, "RB", t);
        press(&mut e, "RB", t);
        assert_eq!(e.outputs(t)[&a()], 0.4);
        for _ in 0..10 {
            press(&mut e, "RB", t);
        }
        assert_eq!(e.outputs(t)[&a()], 1.0);
        for _ in 0..7 {
            press(&mut e, "LB", t);
        }
        // Passe en marche arrière depuis l'arrêt.
        assert_eq!(e.outputs(t)[&a()], -0.4);
        press(&mut e, "X", t);
        assert_eq!(e.outputs(t)[&a()], 0.0);
    }

    #[test]
    fn gachette_et_crans_s_additionnent() {
        let mut e = engine();
        let t = Instant::now();
        press(&mut e, "RB", t);
        e.input("pad1", "RT", 1.0, t);
        // 0.2 (cran) + 0.8 (gâchette exponentielle à fond, max 80) = 1.0
        assert_eq!(e.outputs(t)[&a()], 1.0);
        e.input("pad1", "RT", 0.5, t);
        let v = e.outputs(t)[&a()];
        assert!(v > 0.2 && v < 0.5, "{v}");
    }

    #[test]
    fn bascule_lumiere() {
        let mut e = engine();
        let t = Instant::now();
        press(&mut e, "A", t);
        assert_eq!(e.outputs(t)[&b()], 1.0);
        press(&mut e, "A", t);
        assert_eq!(e.outputs(t)[&b()], 0.0);
    }

    #[test]
    fn luminosite_par_pas_bornee() {
        let mut e = engine();
        let t = Instant::now();
        press(&mut e, "DPad_Down", t);
        assert_eq!(e.outputs(t)[&b()], 0.0);
        for _ in 0..3 {
            press(&mut e, "DPad_Up", t);
        }
        assert_eq!(e.outputs(t)[&b()], 0.6);
    }

    #[test]
    fn changement_de_profil_par_combinaison() {
        let mut e = engine();
        let t = Instant::now();
        assert_eq!(e.active_profile(), Some("conduite"));
        e.input("pad1", "Guide", 1.0, t);
        let fx = press(&mut e, "DPad_Right", t);
        assert_eq!(fx, vec![Effect::ProfileChanged("manoeuvre".into())]);
        // Le DPad_Right seul n'a pas été appliqué (pas de pas de luminosité).
        e.input("pad1", "Guide", 0.0, t);
        // La bride du profil manoeuvre s'applique, les crans sont conservés.
        press(&mut e, "RB", t);
        assert_eq!(e.outputs(t)[&a()], 0.07);
        // L'arrêt d'urgence n'a pas été déclenché par ce maintien.
        assert!(e.tick(t + Duration::from_secs(2)).is_empty());
    }

    #[test]
    fn arret_d_urgence_maintenu() {
        let mut e = engine();
        let t = Instant::now();
        press(&mut e, "RB", t);
        press(&mut e, "A", t);
        e.input("pad1", "Guide", 1.0, t);
        assert!(e.tick(t + Duration::from_millis(500)).is_empty());
        assert_eq!(e.tick(t + Duration::from_millis(1000)), vec![Effect::StopAll]);
        let o = e.outputs(t);
        assert_eq!((o[&a()], o[&b()]), (0.0, 0.0));
    }

    #[test]
    fn perte_de_manette() {
        let mut e = engine();
        let t = Instant::now();
        press(&mut e, "RB", t);
        e.input("pad1", "RT", 1.0, t);
        e.controller_lost("pad1");
        assert_eq!(e.outputs(t)[&a()], 0.0);
    }

    #[test]
    fn autre_manette_ignoree() {
        let mut e = engine();
        let t = Instant::now();
        e.input("_2", "RT", 1.0, t);
        assert_eq!(e.outputs(t)[&a()], 0.0);
    }

    #[test]
    fn manette_joker() {
        let mut c = parse_creation(TRAIN).unwrap();
        c.profiles.get_mut("conduite").unwrap().bindings.push(Binding {
            input: "any:LT".into(),
            target: Targets::One("loco:A".into()),
            mode: Some(Mode::Axis),
            invert: true,
            ..Default::default()
        });
        let mut e = Engine::new(c, None, None);
        let t = Instant::now();
        e.input("_2", "LT", 1.0, t);
        assert_eq!(e.outputs(t)[&a()], -1.0);
    }

    #[test]
    fn inversion_du_canal() {
        let mut c = parse_creation(TRAIN).unwrap();
        c.hubs
            .get_mut("loco")
            .unwrap()
            .channels
            .get_mut("A")
            .unwrap()
            .invert = true;
        let mut e = Engine::new(c, None, None);
        let t = Instant::now();
        press(&mut e, "RB", t);
        assert_eq!(e.outputs(t)[&a()], -0.2);
    }

    #[test]
    fn sequence() {
        let mut c = parse_creation(TRAIN).unwrap();
        c.sequences.insert(
            "aller-retour".into(),
            Sequence {
                repeat: false,
                steps: vec![
                    SequenceStep {
                        target: Targets::One("loco:A".into()),
                        value: 50.0,
                        duration_ms: 1000,
                    },
                    SequenceStep {
                        target: Targets::One("loco:A".into()),
                        value: -50.0,
                        duration_ms: 1000,
                    },
                ],
            },
        );
        let mut e = Engine::new(c, None, None);
        let t = Instant::now();
        assert!(e.start_sequence("aller-retour", t).is_some());
        assert_eq!(e.outputs(t + Duration::from_millis(500))[&a()], 0.5);
        assert_eq!(e.outputs(t + Duration::from_millis(1500))[&a()], -0.5);
        let fx = e.tick(t + Duration::from_millis(2000));
        assert_eq!(fx, vec![Effect::SequenceFinished("aller-retour".into())]);
        assert_eq!(e.outputs(t + Duration::from_millis(2000))[&a()], 0.0);
    }

    #[test]
    fn forme_des_axes() {
        assert_eq!(
            shape_axis(-0.5, Range::Positive, 0.0, Curve::Linear, 1.0, false),
            0.0
        );
        assert_eq!(
            shape_axis(-0.5, Range::Negative, 0.0, Curve::Linear, 1.0, false),
            0.5
        );
        assert_eq!(shape_axis(0.05, Range::Full, 0.1, Curve::Linear, 1.0, false), 0.0);
        assert!((shape_axis(0.5, Range::Full, 0.0, Curve::Exponential, 1.0, false) - 0.25).abs() < 1e-6);
        assert_eq!(shape_axis(1.0, Range::Full, 0.0, Curve::Linear, 0.5, true), -0.5);
    }
}
