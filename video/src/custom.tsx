import React from 'react';
import {Img, staticFile} from 'remotion';
import {Icon, LIGHT_FONT, REG_FONT, Tabs, clamp01, ease, useT} from './ui';

export const gridRect = (W: number, H: number, col: number, row: number, cs: number, rs: number) => {
	const cw = (W - 78) / 4, ch = (H - 90) / 2;
	return {x: 24 + col * (cw + 10), y: 56 + row * (ch + 10), w: cs * cw + (cs - 1) * 10, h: rs * ch + (rs - 1) * 10};
};

export type HomeState = {
	W: number; H: number; appear: number; f: number; span: number; notas: number; swap: number; edit: number; font: string; playing: boolean;
};

const Slot: React.FC<{r: {x: number; y: number; w: number; h: number}; idx: number; st: HomeState; handle?: boolean; children: React.ReactNode; bg?: string; pop?: number}> = ({r, idx, st, handle = true, children, bg, pop = 1}) => {
	const t = useT();
	const p = ease(st.f, st.appear + idx * 4, 20) * pop;
	return (
		<div style={{position: 'absolute', left: r.x, top: r.y, width: r.w, height: r.h, opacity: p, transform: `translateY(${(1 - p) * 10}px) scale(${0.94 + 0.06 * p})`, containerType: 'inline-size'}}>
			<div style={{position: 'absolute', inset: 0, borderRadius: 8, background: bg ?? t.tile, overflow: 'hidden'}}>{children}</div>
			<div style={{position: 'absolute', inset: -3, borderRadius: 10, border: `2px dashed ${t.accent}`, opacity: st.edit}} />
			{handle && <div style={{position: 'absolute', right: -8, bottom: -8, width: 16, height: 16, borderRadius: 16, background: '#fff', boxShadow: `0 0 0 3px ${t.accent}`, opacity: st.edit}} />}
		</div>
	);
};

export const HomeGrid: React.FC<{st: HomeState}> = ({st}) => {
	const t = useT();
	const {W, H} = st;
	const light = st.font === LIGHT_FONT;
	const clock = gridRect(W, H, 0, 0, st.span, 2);
	const notas = gridRect(W, H, 1, 0, 1, 2);
	const wCol = 2 + st.swap, nCol = 3 - st.swap;
	const weather = gridRect(W, H, wCol, 0, 1, 1);
	const next = gridRect(W, H, nCol, 0, 1, 1);
	const music = gridRect(W, H, 2, 1, 2, 1);
	const num = {fontWeight: light ? 300 : 400} as React.CSSProperties;
	return (
		<>
			<Tabs active="Home" />
			<div style={{position: 'absolute', inset: 0, fontFamily: st.font}}>
				<Slot r={clock} idx={0} st={st} bg={t.accent}>
					<div style={{height: '100%', color: t.onAccent, position: 'relative', padding: '5cqw 6cqw', boxSizing: 'border-box'}}>
						<div style={{fontSize: 'max(14px,5cqw)'}}>Bom dia</div>
						<div style={{...num, fontSize: '33cqw', lineHeight: 1, marginTop: '4cqw', letterSpacing: '-0.03em', whiteSpace: 'nowrap'}}>8:54</div>
						<div style={{position: 'absolute', left: '6cqw', bottom: '5cqw', fontSize: 'max(13px,4.4cqw)', whiteSpace: 'nowrap'}}>Quinta, 10 de dez.</div>
						<div style={{position: 'absolute', right: '5cqw', bottom: '5cqw', background: 'rgba(0,0,0,.14)', padding: '9px 16px', borderRadius: 6, fontSize: 14, fontWeight: 600, opacity: clamp01((st.span - 1.5) * 2) * (1 - st.edit), fontFamily: REG_FONT}}>Personalizar</div>
					</div>
				</Slot>
				<Slot r={notas} idx={0} st={st} pop={st.notas}>
					<div style={{padding: '14px 16px', boxSizing: 'border-box'}}>
						<div style={{color: t.accent, fontSize: 15, fontWeight: 600}}>Notas</div>
						{['Comprar café', 'Ligar pra Ana', 'Revisar o PR', 'Ensaiar demo'].map((l) => <div key={l} style={{fontSize: 16, marginTop: 14, color: t.text, whiteSpace: 'nowrap'}}>· {l}</div>)}
					</div>
				</Slot>
				<Slot r={weather} idx={1} st={st} bg={t.light ? '#ead9bd' : '#2a2113'}>
					<div style={{padding: '14px 16px'}}>
						<div style={{color: t.amber, fontSize: 15, fontWeight: 600}}>São Paulo</div>
						<div style={{...num, fontSize: '26cqw', marginTop: 10}}>24°</div>
						<div style={{color: t.dim, fontSize: 14, marginTop: 4}}>Ensolarado</div>
					</div>
				</Slot>
				<Slot r={next} idx={2} st={st}>
					<div style={{padding: '14px 16px'}}>
						<div style={{color: t.dim, fontSize: 15, fontWeight: 600}}>A seguir</div>
						<div style={{...num, fontSize: 24, marginTop: 14, lineHeight: 1.15}}>Reunião de design</div>
						<div style={{color: t.accent, fontSize: 15, marginTop: 8}}>em 36 min</div>
					</div>
				</Slot>
				<Slot r={music} idx={3} st={st} bg={t.light ? '#ecd0da' : '#2a1018'} handle>
					<div style={{height: '100%', padding: '18px 20px', boxSizing: 'border-box', display: 'flex', flexDirection: 'column', justifyContent: 'space-between'}}>
						<div style={{display: 'flex', alignItems: 'center', gap: 16}}>
							<Img src={staticFile('cover.jpg')} style={{width: 64, height: 64, borderRadius: 6, objectFit: 'cover', display: 'block', flex: 'none'}} />
							<div style={{flex: 1, minWidth: 0}}>
								<div style={{...num, fontSize: 18, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis'}}>Everybody Wants to Rule the World</div>
								<div style={{color: t.dim, fontSize: 14}}>Tears for Fears</div>
							</div>
							<Icon n="prev" size={18} color={t.dim} />
							<div style={{width: 44, height: 44, borderRadius: 44, background: t.pink, display: 'grid', placeItems: 'center', flex: 'none'}}><Icon n={st.playing ? 'pause' : 'play'} size={20} color="#1a0610" /></div>
							<Icon n="next" size={18} color={t.dim} />
						</div>
						<div style={{height: 4, borderRadius: 4, background: 'rgba(255,255,255,.15)'}}><div style={{width: '38%', height: '100%', borderRadius: 4, background: t.pink}} /></div>
					</div>
				</Slot>
			</div>
		</>
	);
};

/* ---------- edit panel (below the island) ---------- */
export const PANEL_W = 760;
const WIDGETS: [string, string][] = [['Notas', 'note'], ['Bateria', 'batt'], ['Calendário', 'calc'], ['Relógio', 'reset'], ['Clima', 'monitor'], ['Lembretes', 'pulse']];
export const FONTS = ['Segoe UI', 'Georgia', 'Consolas'];

export const EditPanel: React.FC<{op: number; tab: number; notasPlaced: boolean; accentSel: number; accents: string[]; dd: number; fontName: string; claro: boolean}> = ({op, tab, notasPlaced, accentSel, accents, dd, fontName, claro}) => (
	<div style={{width: PANEL_W, height: 176, borderRadius: 20, background: 'rgba(255,255,255,.82)', boxShadow: '0 14px 40px rgba(0,40,120,.14), 0 0 0 1px rgba(0,0,0,.06)', fontFamily: REG_FONT, color: '#1b1b1b', opacity: op, transform: `translateY(${(1 - op) * 16}px)`, position: 'relative'}}>
		<div style={{position: 'absolute', left: 12, top: 12, display: 'flex', background: 'rgba(0,0,0,.06)', borderRadius: 12, padding: 3, height: 38, boxSizing: 'content-box'}}>
			{['Widgets', 'Aparência'].map((l, i) => (
				<div key={l} style={{width: i ? 124 : 114, height: 38, display: 'grid', placeItems: 'center', borderRadius: 10, fontSize: 17, fontWeight: (i === 0) === (tab < 0.5) ? 600 : 400, background: (i === 0) === (tab < 0.5) ? '#fff' : 'transparent', boxShadow: (i === 0) === (tab < 0.5) ? '0 1px 4px rgba(0,0,0,.14)' : 'none'}}>{l}</div>
			))}
		</div>
		<div style={{position: 'absolute', right: 12, top: 12, width: 110, height: 44, borderRadius: 10, background: '#0078D4', color: '#fff', display: 'grid', placeItems: 'center', fontSize: 17, fontWeight: 600}}>Concluir</div>

		<div style={{position: 'absolute', left: 0, top: 68, right: 0, opacity: 1 - tab}}>
			{WIDGETS.map(([l, ic], i) => (
				<div key={l} style={{position: 'absolute', left: 12 + i * 122, top: 0, width: 112, height: 96, borderRadius: 14, background: '#fff', boxShadow: '0 1px 6px rgba(0,0,0,.1)', display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'center', gap: 8, opacity: i === 0 && notasPlaced ? 0.4 : 1}}>
					<Icon n={ic} size={26} color="#333" /><span style={{fontSize: 15}}>{i === 0 && notasPlaced ? 'Adicionado' : l}</span>
				</div>
			))}
		</div>

		<div style={{position: 'absolute', left: 0, top: 68, right: 0, opacity: tab}}>
			<div style={{position: 'absolute', left: 14, top: 14, fontSize: 15, color: '#555'}}>Cor</div>
			{accents.map((c, i) => (
				<div key={c} style={{position: 'absolute', left: 64 + i * 66, top: 6, width: 52, height: 40, borderRadius: 12, background: c, outline: i === accentSel ? '3px solid #1b1b1b' : 'none', outlineOffset: 3}} />
			))}
			<div style={{position: 'absolute', left: 392, top: 14, fontSize: 15, color: '#555'}}>Fonte</div>
			<div style={{position: 'absolute', left: 440, top: 2, width: 140, height: 48, borderRadius: 10, background: '#fff', boxShadow: '0 0 0 1px rgba(0,0,0,.12)', display: 'flex', alignItems: 'center', justifyContent: 'space-between', padding: '0 12px', boxSizing: 'border-box', fontSize: 16}}>
				<span>{fontName}</span><span style={{fontSize: 12}}>⌄</span>
			</div>
			<div style={{position: 'absolute', left: 600, top: 14, fontSize: 15, color: '#555'}}>Tema</div>
			<div style={{position: 'absolute', left: 646, top: 2, display: 'flex', background: 'rgba(0,0,0,.06)', borderRadius: 10, padding: 3, height: 42, width: 102}}>
				{['Escuro', 'Claro'].map((l, i) => (
					<div key={l} style={{flex: 1, display: 'grid', placeItems: 'center', borderRadius: 8, fontSize: 13, background: (i === 1) === claro ? '#fff' : 'transparent', fontWeight: (i === 1) === claro ? 600 : 400}}>{l}</div>
				))}
			</div>
			<div style={{position: 'absolute', left: 440, top: 56, width: 140, borderRadius: 10, background: '#fff', boxShadow: '0 10px 30px rgba(0,0,0,.2), 0 0 0 1px rgba(0,0,0,.08)', opacity: dd, transform: `translateY(${(1 - dd) * -6}px)`, zIndex: 5, overflow: 'hidden', pointerEvents: 'none'}}>
				{FONTS.map((n) => <div key={n} style={{height: 40, display: 'flex', alignItems: 'center', padding: '0 12px', fontSize: 16, fontFamily: n === 'Segoe UI' ? REG_FONT : n === 'Georgia' ? 'Georgia,serif' : 'Consolas,monospace', fontWeight: n === fontName ? 700 : 400, background: n === fontName ? 'rgba(0,120,212,.1)' : 'transparent'}}>{n}</div>)}
			</div>
		</div>
	</div>
);

export const fontAt = (f: number) => (f < 1456 ? LIGHT_FONT : f < 1504 ? 'Georgia,serif' : 'Consolas,monospace');
export const fontName = (f: number) => (f < 1456 ? 'Segoe UI' : f < 1504 ? 'Georgia' : 'Consolas');
