import React, {createContext, useContext} from 'react';
import {Easing, interpolate, spring, useCurrentFrame, useVideoConfig} from 'remotion';

export type Theme = {
	text: string; dim: string; faint: string; tile: string; tileHi: string; island: string;
	accent: string; onAccent: string; pink: string; amber: string; green: string; light: boolean;
	font?: string; lightFont?: string;
};
export const DARK: Theme = {
	text: '#fff', dim: 'rgba(255,255,255,.72)', faint: 'rgba(255,255,255,.5)',
	tile: '#1a1a1a', tileHi: '#262626', island: '#000',
	accent: '#4cc2ff', onAccent: '#04121a', pink: '#ff7eb0', amber: '#ffb454', green: '#7ee0a6', light: false,
};
export const LIGHT: Theme = {
	text: '#111', dim: 'rgba(0,0,0,.72)', faint: 'rgba(0,0,0,.55)',
	tile: '#e4e4e6', tileHi: '#d6d6d9', island: '#f6f6f7',
	accent: '#4cc2ff', onAccent: '#04121a', pink: '#c2417c', amber: '#a86400', green: '#1f8a55', light: true,
};
export const ThemeCtx = createContext<Theme>(DARK);
export const useT = () => useContext(ThemeCtx);

export const LIGHT_FONT = '"Segoe UI Light","Segoe UI",system-ui,sans-serif';
export const REG_FONT = '"Segoe UI","Segoe UI Variable Text",system-ui,sans-serif';
export const ACCENTS = ['#4cc2ff', '#7ee0a6', '#ffb454', '#ff7eb0', '#a99bff'];

export const clamp01 = (v: number) => Math.max(0, Math.min(1, v));
export const lerp = (a: number, b: number, t: number) => a + (b - a) * t;

/** spring 0..1 starting at `at` (local frame) */
export const EASE = Easing.bezier(0.22, 1, 0.36, 1);
export const ease = (frame: number, at: number, dur = 20) => interpolate(frame, [at, at + dur], [0, 1], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp', easing: EASE});
export const useSpr = (at: number, damping = 30, stiffness = 120) => {
	const frame = useCurrentFrame();
	const {fps} = useVideoConfig();
	return spring({frame: frame - at, fps, config: {damping, stiffness, mass: 1}});
};

/** open amount: opens at openAt, closes at closeAt */
export const useOpen = (openAt: number, closeAt = 99999) => {
	const frame = useCurrentFrame();
	const {fps} = useVideoConfig();
	const o = spring({frame: frame - openAt, fps, config: {damping: 28, stiffness: 110, mass: 1}});
	const c = frame >= closeAt ? spring({frame: frame - closeAt, fps, config: {damping: 30, stiffness: 150}}) : 0;
	return o * (1 - c);
};

export const Enter: React.FC<{at: number; children: React.ReactNode; style?: React.CSSProperties; y?: number}> = ({at, children, style, y = 10}) => {
	const p = ease(useCurrentFrame(), at, 14);
	return <div style={{opacity: p, transform: `translateY(${(1 - p) * y}px)`, ...style}}>{children}</div>;
};

export const Words: React.FC<{
	text: string; at?: number; gap?: number; size?: number; hi?: string[]; color?: string; weight?: number;
	align?: 'left' | 'center' | 'right'; style?: React.CSSProperties; font?: string;
}> = ({text, at = 0, gap = 4, size = 96, hi = [], color, align = 'left', style, font = LIGHT_FONT, weight = 300}) => {
	const t = useT();
	const frame = useCurrentFrame();
	const {fps} = useVideoConfig();
	const words = text.split(' ');
	return (
		<div style={{fontFamily: font, fontWeight: weight, fontSize: size, lineHeight: 1.08, letterSpacing: -size * 0.012, textAlign: align, color: color ?? '#fff', ...style}}>
			{words.map((w, i) => {
				const p = interpolate(frame, [at + i * gap, at + i * gap + 16], [0, 1], {extrapolateLeft: 'clamp', extrapolateRight: 'clamp', easing: Easing.bezier(0.1, 0.9, 0.2, 1)});
				const on = hi.includes(w.replace(/[.,!?]/g, ''));
				return (
					<span key={i} style={{
						display: 'inline-block', marginRight: i < words.length - 1 ? size * 0.26 : 0,
						opacity: p, transform: `translateY(${(1 - p) * size * 0.2}px)`, padding: on ? '0 .16em' : 0, marginLeft: on ? '-.16em' : 0, borderRadius: '.2em', backgroundImage: on ? 'linear-gradient(rgba(169,155,255,.38),rgba(169,155,255,.38))' : undefined, backgroundRepeat: 'no-repeat', backgroundSize: `${on ? ease(frame, at + i * gap + 12, 16) * 100 : 0}% 100%`,
					}}>{w}</span>
				);
			})}
		</div>
	);
};

const ICONS: Record<string, string> = {
	moon: 'M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z',
	lock: 'M6 11h12v9H6z M8 11V8a4 4 0 0 1 8 0v3',
	gear: 'M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M18.4 5.6l-2.1 2.1M7.7 16.3l-2.1 2.1',
	trash: 'M5 7h14M9 7V4h6v3M7 7l1 13h8l1-13',
	calc: 'M7 3h10v18H7z M9.5 6h5v3h-5z M9 13h1M12 13h1M15 13h0M9 16h1M12 16h1M9 19h1M12 19h1',
	monitor: 'M3 5h18v11H3z M9 20h6M12 16v4',
	camera: 'M3 7h12v10H3z M15 11l6-3v8l-6-3',
	printer: 'M7 8V3h10v5M7 17H4v-7h16v7h-3M7 14h10v7H7z',
	shot: 'M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4 M9 9h6v6H9z',
	pulse: 'M3 12h4l2-6 4 12 2-6h6',
	power: 'M12 3v8M6.3 6.3a8 8 0 1 0 11.4 0',
	note: 'M9 18V6l10-2v12 M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0z M19 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z',
	prev: 'M6 5v14 M19 5 9 12l10 7z',
	next: 'M18 5v14 M5 5l10 7-10 7z',
	vol: 'M4 9v6h4l5 4V5L8 9z M16 9a4 4 0 0 1 0 6',
	reset: 'M4 12a8 8 0 1 0 3-6.2 M4 4v5h5',
	batt: 'M3 8h16v8H3z M21 11v2',
};
export const Icon: React.FC<{n: string; size?: number; color?: string; fill?: boolean}> = ({n, size = 20, color, fill}) => {
	const t = useT();
	if (n === 'play') return <svg width={size} height={size} viewBox="0 0 24 24"><path d="M8 5v14l11-7z" fill={color ?? t.text} /></svg>;
	if (n === 'pause') return <svg width={size} height={size} viewBox="0 0 24 24"><path d="M7 5h3.5v14H7zM13.5 5H17v14h-3.5z" fill={color ?? t.text} /></svg>;
	return (
		<svg width={size} height={size} viewBox="0 0 24 24" fill={fill ? color ?? t.text : 'none'} stroke={color ?? t.text} strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round">
			<path d={ICONS[n]} />
		</svg>
	);
};

export const Tabs: React.FC<{active: string}> = ({active}) => {
	const t = useT();
	return (
		<div style={{display: 'flex', gap: 24, padding: '16px 24px 0', height: 56, fontFamily: LIGHT_FONT, fontSize: 19, fontWeight: 300}}>
			{[['Home','Início'], ['Music','Música'], ['Timer','Timer'], ['Reminders','Lembretes'], ['Clipboard','Clipboard'], ['Agenda','Agenda'], ['Controls','Controles'], ['Settings','Ajustes']].map(([n, l]) => (
				<div key={n} style={{color: n === active ? t.text : t.faint, borderBottom: `2px solid ${n === active ? t.accent : 'transparent'}`, height: 28}}>{l}</div>
			))}
		</div>
	);
};

export const Tile: React.FC<{style?: React.CSSProperties; children?: React.ReactNode; bg?: string}> = ({style, children, bg}) => {
	const t = useT();
	return <div style={{background: bg ?? t.tile, borderRadius: 8, ...style}}>{children}</div>;
};

export const Cursor: React.FC<{x: number; y: number; press?: number}> = ({x, y, press = 0}) => (
	<svg width={40} height={40} viewBox="0 0 24 24" style={{position: 'absolute', left: x, top: y, transform: `scale(${1 - press * 0.15})`, transformOrigin: '4px 3px', filter: 'drop-shadow(0 3px 6px rgba(0,0,0,.5))', zIndex: 50}}>
		<path d="M4 2l15 9.5-6.5 1.6L9.2 20z" fill="#fff" stroke="#000" strokeWidth={1.3} strokeLinejoin="round" />
	</svg>
);
