// French: closing while work runs, and notifications (alerts.ts). The question's own words are also in the shell
// (apps/desktop/src/words/fr.ts): change both.
import type { Partly } from '../waiting'
import { formatsOf } from '../intl'
import type { alertsEn } from '../alerts'

const f = formatsOf('fr')

export const alertsFr: Partly<typeof alertsEn> = {
  closing: {
    ask: { close: 'Travail en cours. Fermer quand même ?', update: 'Travail en cours. Mettre à jour quand même ?' },
    done: 'Le travail est terminé.',
    keep: 'Continuer',
    whenDone: { close: 'Fermer à la fin', update: 'Mettre à jour à la fin' },
    now: { close: 'Fermer maintenant', update: 'Mettre à jour maintenant' },
    go: { close: 'Fermer OVS', update: 'Mettre à jour' },
    waiting: 'en attente',
    working: 'en cours',
    lost: { close: 'Avancement perdu si vous fermez', update: 'Avancement perdu si vous mettez à jour' },
    more: (n) => `et ${f.num(n)} de plus`,
    region: 'Fermeture à la fin du travail',
    strip: { close: 'OVS se fermera à la fin du travail', update: 'OVS se mettra à jour à la fin du travail' },
    keepOpen: 'Laisser ouvert',
    stayed: (names) => `OVS est resté ouvert. Travail non terminé : ${names}`,
    stayedCore: 'OVS est resté ouvert : son noyau s’est arrêté, le travail n’a pas pu finir.',
    dismiss: 'Fermer',
  },
  notify: {
    section: 'Notifications',
    on: 'Afficher les notifications',
    onHint: 'Quand un travail de 10 secondes ou plus se termine pendant que vous êtes dans une autre fenêtre.',
    which: 'Me prévenir pour',
    kinds: { renders: 'Exports', made: 'Créations par IA', installs: 'Installations', agent: 'L’agent : il a fini, ou il attend une réponse' },
    sound: 'Son',
    mute: 'Silence',
    muteFor: { off: 'Désactivé', hour: '1 heure', morning: 'Jusqu’au matin', always: 'Jusqu’à réactivation' },
    mutedUntil: (when) => `En silence jusqu’à ${when}`,
    muted: 'En silence',
    turnOn: 'Réactiver',
    bell: 'Couper les notifications',
    test: 'Tester',
    windowsOff: 'Les notifications d’OVS sont désactivées dans Windows.',
    openWindows: 'Ouvrir les paramètres',
    dev: 'Lancé depuis les sources, OVS n’envoie pas de notifications.',
    desktopOnly: 'Les notifications fonctionnent dans l’application de bureau.',
  },
}
