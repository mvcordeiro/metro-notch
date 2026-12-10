import React from 'react';
import {Img, staticFile} from 'remotion';
import {Enter, LIGHT_FONT, REG_FONT, Theme, clamp01, ease, lerp, useT} from './ui';

/* Everything here mirrors the real app (ui/*.slint) in its own logical pixels: island width 700. */

export const rgb = (c: string): [number, number, number] => {
	if (c[0] === '#') {
		let h = c.slice(1);
		if (h.length === 3) h = h.split('').map((x) => x + x).join('');
		return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
	}
	const m = c.match(/[\d.]+/g)!.map(Number);
	return [m[0], m[1], m[2]];
};
export const al = (c: string, a: number) => {
	const [r, g, b] = rgb(c);
	return `rgba(${Math.round(r)},${Math.round(g)},${Math.round(b)},${a})`;
};

const ICONF = '"Segoe Fluent Icons","Segoe MDL2 Assets"';
export const G: React.FC<{c: string; s?: number; color?: string; style?: React.CSSProperties}> = ({c, s = 18, color, style}) => {
	const t = useT();
	return <span style={{fontFamily: ICONF, fontSize: s, lineHeight: 1, color: color ?? t.text, display: 'inline-block', ...style}}>{c}</span>;
};
const lf = (t: Theme) => t.lightFont ?? LIGHT_FONT;

/* ---------------- tabs ---------------- */
const TABW = [38, 52, 38, 72, 68, 54, 67, 52];
const TABN = ['Início', 'Música', 'Timer', 'Lembretes', 'Clipboard', 'Agenda', 'Controles', 'Ajustes'];
const TABX: number[] = [];
TABW.reduce((x, w, i) => { TABX[i] = x; return x + w + 17; }, 22);
const monoLayout = (): [number[], number[]] => { const xs: number[] = [], ws = TABN.map((n) => Math.round(n.length * 8.6)); ws.reduce((x, w, i) => { xs[i] = x; return x + w + 14; }, 22); return [xs, ws]; };
export const tabC = (i: number): [number, number] => [TABX[i] + TABW[i] / 2, 21];

export const TabStrip: React.FC<{cur: number}> = ({cur}) => {
	const t = useT();
	const mono = (t.font ?? '').includes('Consolas');
	const [TX, TW] = mono ? monoLayout() : [TABX, TABW];
	const lo = Math.floor(cur), hi = Math.min(7, lo + 1), fr = cur - lo;
	const ux = lerp(TX[lo], TX[hi], fr), uw = lerp(TW[lo], TW[hi], fr);
	return (
		<div style={{position: 'absolute', left: 0, top: 6, height: 30, width: 700, fontFamily: lf(t), fontWeight: 300, fontSize: mono ? 15.5 : 17}}>
			{TABN.map((n, i) => (
				<div key={n} style={{position: 'absolute', left: TX[i], top: 0, height: 30, lineHeight: '28px', whiteSpace: 'nowrap', color: al(t.text, 0.5 + 0.5 * clamp01(1 - Math.abs(cur - i))) }}>{n}</div>
			))}
			<div style={{position: 'absolute', left: ux, width: uw, top: 28, height: 2, background: t.accent}} />
		</div>
	);
};

/* ---------------- small widgets ---------------- */
const Btn: React.FC<{glyph?: string; label: string; style?: React.CSSProperties; dim?: boolean}> = ({glyph, label, style, dim}) => {
	const t = useT();
	return (
		<div style={{display: 'inline-flex', alignItems: 'center', gap: 6, height: 30, padding: '0 12px', borderRadius: 6, background: al(t.text, 0.12), fontSize: 13, color: t.text, opacity: dim ? 0.4 : 1, whiteSpace: 'nowrap', boxSizing: 'border-box', ...style}}>
			{glyph && <G c={glyph} s={13} />}{label}
		</div>
	);
};
const Segmented: React.FC<{opts: string[]; cur: number; w: number; h?: number}> = ({opts, cur, w, h = 30}) => {
	const t = useT();
	return (
		<div style={{display: 'flex', width: w, height: h, borderRadius: 6, padding: 3, boxSizing: 'border-box', background: al(t.text, 0.08), fontSize: 12.5, fontWeight: 600}}>
			{opts.map((o, i) => (
				<div key={o} style={{flex: 1, display: 'grid', placeItems: 'center', borderRadius: 4, background: i === cur ? t.accent : 'transparent', color: i === cur ? t.onAccent : t.text, whiteSpace: 'nowrap'}}>{o}</div>
			))}
		</div>
	);
};
const Bar: React.FC<{v: number; thumb?: boolean; ink?: string; h?: number}> = ({v, thumb, ink, h = 4}) => {
	const t = useT();
	return (
		<div style={{position: 'relative', height: h, borderRadius: h, background: al(t.text, 0.2)}}>
			<div style={{width: `${clamp01(v) * 100}%`, height: '100%', borderRadius: h, background: ink ?? t.accent}} />
			{thumb && <div style={{position: 'absolute', left: `calc(${clamp01(v) * 100}% - 7px)`, top: h / 2 - 7, width: 14, height: 14, borderRadius: 14, background: t.text}} />}
		</div>
	);
};

/* ---------------- HOME ---------------- */
const COLW = 157, GAP = 8;
export const cellRect = (col: number, row: number, w: number, h: number, H: number, p3: number) => {
	const ph = H - 44;
	const rh = lerp((ph - 24 - GAP) / 2, (ph - 24 - 2 * GAP) / 3, p3);
	return {x: 24 + col * (COLW + GAP), y: 44 + row * (rh + GAP), w: w * COLW + (w - 1) * GAP, h: h * rh + (h - 1) * GAP, rh};
};

const TINTS = (t: Theme) => [null, t.accent, t.green, t.amber, t.pink, '#b794f6', '#3dd6d0', '#ff6b6b'];

type Rect = {x: number; y: number; w: number; h: number};
const Slot: React.FC<{r: Rect; bg: string; shown: number; ed: number; narrow?: boolean; lift?: number; hl?: boolean; pal?: number; tint?: number; resizing?: number; children: React.ReactNode}> = ({r, bg, shown, ed, narrow, lift = 0, pal = 0, tint = 0, resizing = 0, children}) => {
	const t = useT();
	const tints = TINTS(t);
	const barW = lerp(88, 156, pal);
	const shift = narrow ? 30 * ed : 0;
	return (
		<div style={{position: 'absolute', left: r.x, top: r.y, width: r.w, height: r.h, opacity: shown, transform: `translateX(${(1 - shown) * 20}px) scale(${1 + 0.02 * lift})`, zIndex: lift > 0.01 ? 10 : 0, filter: lift > 0.01 ? `drop-shadow(0 10px 18px rgba(0,0,0,${0.35 * lift}))` : undefined}}>
			<div style={{position: 'absolute', inset: 0, borderRadius: 6, background: bg, overflow: 'hidden'}}>
				<div style={{position: 'absolute', left: 0, right: 0, top: shift, bottom: 0, opacity: 1 - 0.55 * ed}}>{children}</div>
			</div>
			{ed > 0.01 && (
				<div style={{position: 'absolute', inset: 0, opacity: ed}}>
					<div style={{position: 'absolute', left: (r.w - barW) / 2, top: 8, width: barW, height: 28, borderRadius: 6, background: al(t.island, 0.82), overflow: 'hidden'}}>
						<div style={{position: 'absolute', inset: 0, display: 'flex', justifyContent: 'center', alignItems: 'center', gap: 4, opacity: 1 - pal}}>
							<svg width={24} height={24} viewBox="0 0 24 24"><path d="M7.4 5a1.6 1.6 0 1 0 3.2 0a1.6 1.6 0 1 0 -3.2 0zM13.4 5a1.6 1.6 0 1 0 3.2 0a1.6 1.6 0 1 0 -3.2 0zM7.4 12a1.6 1.6 0 1 0 3.2 0a1.6 1.6 0 1 0 -3.2 0zM13.4 12a1.6 1.6 0 1 0 3.2 0a1.6 1.6 0 1 0 -3.2 0zM7.4 19a1.6 1.6 0 1 0 3.2 0a1.6 1.6 0 1 0 -3.2 0zM13.4 19a1.6 1.6 0 1 0 3.2 0a1.6 1.6 0 1 0 -3.2 0z" fill={t.text} /></svg>
							<svg width={24} height={24} viewBox="0 0 24 24" fill="none" stroke={t.text} strokeWidth={2} strokeLinecap="round" strokeLinejoin="round"><path d="M12 3a9 9 0 1 0 0 18c1.1 0 1.7-.8 1.7-1.7 0-.5-.2-.9-.5-1.2-.3-.4-.5-.7-.5-1.2 0-.9.7-1.6 1.6-1.6H16a5 5 0 0 0 5-5c0-3.9-4-7.3-9-7.3zM7.5 11.5h.01M10 7.5h.01M15 7.5h.01" /></svg>
							<svg width={24} height={24} viewBox="0 0 24 24" fill="none" stroke={t.text} strokeWidth={2} strokeLinecap="round"><path d="M6 6l12 12M18 6L6 18" /></svg>
						</div>
						<div style={{position: 'absolute', inset: 0, display: 'flex', justifyContent: 'center', alignItems: 'center', gap: 2, opacity: pal}}>
							{[0, 1, 2, 3, 4, 5, 6, 7].map((k) => (
								<div key={k} style={{width: 16, height: 16, borderRadius: 8, boxSizing: 'border-box', background: tints[k] ?? 'transparent', border: k === 0 || tint === k ? `2px solid ${tint === k ? t.text : al(t.text, 0.5)}` : 'none'}} />
							))}
						</div>
					</div>
					{[[0, 0], [1, 0], [0, 1], [1, 1]].map(([sx, sy]) => {
						const act = resizing > 0 && sx === 1 && sy === 1;
						const d = sx ? (sy ? 'M11 1 V11 H1' : 'M1 1 H11 V11') : sy ? 'M1 1 V11 H11' : 'M1 11 V1 H11';
						return (
							<svg key={`${sx}${sy}`} width={12} height={12} viewBox="0 0 12 12" style={{position: 'absolute', left: sx ? r.w - 16 : 4, top: sy ? r.h - 16 : 4}}>
								<path d={d} fill="none" stroke={act ? t.accent : t.text} strokeWidth={2.5} strokeLinecap="round" strokeLinejoin="round" />
							</svg>
						);
					})}
				</div>
			)}
		</div>
	);
};

const Head: React.FC<{c: string; text: string; ink: string}> = ({c, text, ink}) => (
	<div style={{display: 'flex', alignItems: 'center', height: 20, gap: 4, color: ink, fontSize: 12, fontWeight: 600}}>
		<span style={{width: 18, display: 'inline-flex', justifyContent: 'center'}}><G c={c} s={14} color={ink} /></span>{text}
	</div>
);

export const LYRICS = [
	'Letras sincronizadas, linha por linha',
	'no ritmo exato da música',
	'sem tirar os olhos',
	'do que você está fazendo',
	'tudo na ilha, ao alcance',
	'de um passo do cursor',
];

export type HS = {
	f: number; H: number; p3: number; ed: number; appear: number; picker: number; scroll: number; pal: number; tint: number;
	bShow: number; bCol: number; bW: number; drag: number; rsz: number; playing: boolean; prog: number; hoverK: number; pressK: number; lyr: number;
};

const PKN = ['Relógio', 'Clima', 'A seguir', 'Música', 'Próximo evento', 'Timer', 'Lembretes', 'Clipboard', 'Bateria', 'Volume', 'Brilho', 'Sistema', 'Calendário', 'Relógio mundial', 'Ações rápidas', 'E-mails não lidos', 'Nota', 'Agenda'];
const PKB = ['Hora, saudação e data', 'Temperatura e previsão', 'Timer ou próximo lembrete', 'Tocando agora com letra', 'Próximos eventos do calendário', 'Inicie e acompanhe um timer de foco', 'Suas próximas tarefas', 'Último item copiado', 'Nível da bateria', 'Controle rápido de volume', 'Controle rápido de brilho', 'Uso de CPU e memória', 'Mini calendário do mês', 'Outro fuso horário', 'Captura de tela, bloquear e mais', 'Quantidade de e-mails não lidos', 'Nota de texto livre', 'Seus próximos eventos num relance'];
const PKG = ['', '', '', '', '', '', '', '', '', '', '', '', '', '', '', '', '', ''];
const PKP = ['8:54', '24°', '...', '♪', '14:30', '25:00', '- - -', 'Ctrl+V', '82%', '50%', '50%', 'CPU', '10', '21:54', '+ + +', '3', 'Aa', '14:30'];
const PKS = ['2x2', '1x1', '1x1', '2x1', '2x1', '1x1', '2x2', '2x1', '1x1', '2x1', '2x1', '1x1', '2x2', '1x1', '2x1', '1x1', '2x1', '2x2'];
const kFill = (t: Theme, k: number) => (k === 0 ? t.accent : k === 1 ? al(t.amber, 0.2) : k === 3 ? al(t.pink, 0.18) : t.tile);
const kInk = (t: Theme, k: number) => (k === 0 ? t.onAccent : [1, 10, 16].includes(k) ? t.amber : [2, 5, 8].includes(k) ? t.green : [3, 15].includes(k) ? t.pink : t.accent);

export const HomePage: React.FC<{s: HS}> = ({s}) => {
	const t = useT();
	const {f, H, p3, ed} = s;
	const tints = TINTS(t);
	const sh = (i: number) => ease(f, s.appear + i * 5, 18);
	const clock = cellRect(0, 0, 2, 2, H, p3);
	const weather = cellRect(2, 0, 1, 1, H, p3);
	const next = cellRect(3, 0, 1, 1, H, p3);
	const music = cellRect(2, 1, 2, 1, H, p3);
	const batt = cellRect(s.bCol, 2, s.bW, 1, H, p3);
	const bTint = s.tint > 0 ? tints[s.tint]! : null;
	const lyrI = Math.min(LYRICS.length - 2, Math.floor(s.lyr));
	const pages = H - 44;
	const row3Free = ed;
	const snapCol = Math.round(s.bCol);
	const dropR = cellRect(snapCol, 2, 1, 1, H, p3);
	const pk = s.picker;
	const lf_ = lf(t);
	const musicLyrics = music.h - 28 - 78 >= 44;
	return (
		<>
			{/* guides */}
			{ed > 0.01 && [0, 1, 2].flatMap((r) => [0, 1, 2, 3].map((c) => {
				const g = cellRect(c, r, 1, 1, H, p3);
				return <div key={`${r}${c}`} style={{position: 'absolute', left: g.x, top: g.y, width: g.w, height: g.h, borderRadius: 6, boxSizing: 'border-box', background: al(t.text, 0.08), border: `1px solid ${al(t.text, 0.08)}`, opacity: ed * (r === 2 ? p3 : 1)}} />;
			}))}
			{s.drag > 0.01 && s.drag < 0.99 && <div style={{position: 'absolute', left: dropR.x, top: dropR.y, width: dropR.w, height: dropR.h, borderRadius: 6, boxSizing: 'border-box', background: al(t.accent, 0.14), border: `2px solid ${t.accent}`, opacity: 1}} />}

			{/* clock */}
			<Slot r={clock} bg={t.accent} shown={sh(0)} ed={ed}>
				<div style={{position: 'absolute', left: 22, top: 20, right: 18, color: t.onAccent}}>
					<div style={{fontSize: 16, color: al(t.onAccent, 0.75), height: 22}}>Bom dia</div>
					<div style={{fontFamily: lf_, fontWeight: 300, fontSize: 87, lineHeight: 1.2, letterSpacing: -2}}>8:54</div>
				</div>
				<div style={{position: 'absolute', left: 22, bottom: 18, fontSize: 16, color: al(t.onAccent, 0.75)}}>Quinta, 10 de dezembro</div>
			</Slot>

			{/* weather */}
			<Slot r={weather} bg={al(t.amber, 0.2)} shown={sh(1)} ed={ed} narrow={weather.h < 200 && true}>
				<div style={{position: 'absolute', left: 16, top: 10}}><G c={''} s={24} color={t.amber} /></div>
				<div style={{position: 'absolute', right: 12, top: 10, width: 36, height: 22, borderRadius: 11, background: al(t.text, 0.12), display: 'grid', placeItems: 'center', fontSize: 12, color: al(t.text, 0.72)}}>°C</div>
				<div style={{position: 'absolute', left: 16, top: 38, fontFamily: lf_, fontWeight: 300, fontSize: 38, color: t.text, lineHeight: 1.3}}>24°</div>
				<div style={{position: 'absolute', left: 16, top: 38 + 49, fontSize: 12, color: al(t.text, 0.72)}}>Ensolarado</div>
				<div style={{position: 'absolute', left: 16, top: 38 + 49 + 18, fontSize: 12, color: al(t.text, 0.5)}}>↑ 28°  ↓ 19°</div>
			</Slot>

			{/* next up */}
			<Slot r={next} bg={t.tile} shown={sh(2)} ed={ed} narrow>
				<div style={{padding: 16}}>
					<div style={{fontSize: 12, fontWeight: 600, color: al(t.text, 0.72)}}>A seguir</div>
					<div style={{fontSize: 16, fontWeight: 600, color: t.text, marginTop: 6, lineHeight: 1.25}}>Reunião de design</div>
					<div style={{fontSize: 12, color: t.green, marginTop: 6}}>em 36 min</div>
				</div>
			</Slot>

			{/* music */}
			<Slot r={music} bg={al(t.pink, 0.18)} shown={sh(3)} ed={ed} narrow>
				<Img src={staticFile('cover.jpg')} style={{position: 'absolute', left: 16, top: 16, width: 56, height: 56, borderRadius: 3, objectFit: 'cover'}} />
				<div style={{position: 'absolute', left: 82, top: 16, width: music.w - 82 - 112, fontSize: 15, fontWeight: 600, color: t.text, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis'}}>Everybody Wants to Rule the World</div>
				<div style={{position: 'absolute', left: 82, top: 38, fontSize: 12, color: al(t.text, 0.72)}}>Tears for Fears</div>
				<div style={{position: 'absolute', left: 82, top: 56, fontSize: 11, color: al(t.text, 0.5)}}>Spotify</div>
				<div style={{position: 'absolute', left: music.w - 100, top: 22, width: 88, height: 28, display: 'flex', alignItems: 'center', justifyContent: 'space-between'}}>
					<svg width={16} height={16} viewBox="0 0 24 24"><path d="M6 5h2v14H6zM20 5v14L9 12z" fill={t.text} /></svg>
					<div style={{width: 28, height: 28, borderRadius: 14, background: t.pink, display: 'grid', placeItems: 'center'}}>
						<svg width={14} height={14} viewBox="0 0 24 24"><path d={s.playing ? 'M6 4h4v16H6zM14 4h4v16h-4z' : 'M7 4.5v15l13-7.5z'} fill={t.island} /></svg>
					</div>
					<svg width={16} height={16} viewBox="0 0 24 24"><path d="M16 5h2v14h-2zM4 5v14l11-7z" fill={t.text} /></svg>
				</div>
				{musicLyrics && (
					<>
						<div style={{position: 'absolute', left: 16, right: 16, top: 78, height: 22, fontSize: 14, fontWeight: 600, color: t.text, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis'}}>{LYRICS[lyrI]}</div>
						<div style={{position: 'absolute', left: 16, right: 16, top: 100, height: 22, fontSize: 12, color: al(t.text, 0.72), whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', lineHeight: '22px'}}>{LYRICS[lyrI + 1]}</div>
					</>
				)}
				<div style={{position: 'absolute', left: 16, right: 16, bottom: 18, height: 3, background: al(t.text, 0.2)}}><div style={{width: `${s.prog * 100}%`, height: '100%', background: t.pink}} /></div>
			</Slot>

			{/* battery (added in the video) */}
			{s.bShow > 0.01 && (
				<Slot r={batt} bg={bTint ? al(bTint, 0.22) : t.tile} shown={s.bShow} ed={ed} narrow={false} lift={s.drag > 0 && s.drag < 1 ? 1 : 0} pal={s.pal} tint={s.tint} resizing={s.rsz > 0 && s.rsz < 1 ? 1 : 0}>
					<div style={{position: 'absolute', left: 16, top: 14, right: 16}}><Head c={''} text="Bateria" ink={bTint ?? t.green} /></div>
					<div style={{position: 'absolute', left: 16, top: 34, fontFamily: lf_, fontWeight: 300, fontSize: 33, color: t.text, lineHeight: 1.3}}>82%</div>
					<div style={{position: 'absolute', left: 16, top: 34 + 43 + 2, fontSize: 12, color: al(t.text, 0.72)}}>Na bateria</div>
					<div style={{position: 'absolute', left: 16, right: 16, bottom: 14, height: 10, background: al(t.text, 0.2), borderRadius: 2}}><div style={{width: '82%', height: '100%', background: bTint ?? t.green, borderRadius: 2}} /></div>
				</Slot>
			)}

			{/* add-widget picker */}
			{pk > 0.01 && (
				<div style={{position: 'absolute', left: lerp(700 + 12, 414, pk), top: 44, width: 276, height: pages - 6, borderRadius: 8, boxSizing: 'border-box', background: t.island, border: `1px solid ${al(t.text, 0.2)}`, zIndex: 31, overflow: 'hidden'}}>
					<div style={{position: 'absolute', left: 14, top: 8, fontSize: 14, fontWeight: 600, color: t.text}}>Adicionar widget</div>
					<div style={{position: 'absolute', right: 14, top: 10, fontSize: 12, color: al(t.text, 0.72)}}>{4 + (s.bShow > 0.5 ? 1 : 0)}</div>
					<div style={{position: 'absolute', left: 0, top: 38, width: 276, height: pages - 6 - 44, overflow: 'hidden'}}>
						<div style={{position: 'absolute', left: 0, top: -s.scroll, width: 276}}>
							{PKN.map((n, k) => (
								<div key={n} style={{position: 'absolute', left: 6, top: k * 58, width: 264, height: 56, borderRadius: 6, background: s.hoverK === k ? al(t.text, 0.12) : 'transparent', transform: s.pressK === k ? 'scale(.97)' : undefined}}>
									<div style={{position: 'absolute', left: 8, top: 8, width: 64, height: 40, borderRadius: 4, overflow: 'hidden', background: kFill(t, k)}}>
										<div style={{position: 'absolute', left: 3, top: 2}}><G c={PKG[k]} s={11} color={kInk(t, k)} /></div>
										<div style={{position: 'absolute', left: 4, right: 4, top: 14, bottom: 2, display: 'grid', placeItems: 'center', fontFamily: lf_, fontWeight: 300, fontSize: 15, color: k === 0 ? t.onAccent : t.text, whiteSpace: 'nowrap'}}>{PKP[k]}</div>
									</div>
									<div style={{position: 'absolute', left: 82, top: 8, width: 140, fontSize: 13, fontWeight: 600, color: t.text, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis'}}>{n}</div>
									<div style={{position: 'absolute', left: 82, top: 28, width: 174, fontSize: 11, color: al(t.text, 0.5), whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis'}}>{PKB[k]}</div>
									<div style={{position: 'absolute', right: 8, top: 9, fontSize: 11, color: al(t.text, 0.5)}}>{PKS[k]}</div>
								</div>
							))}
						</div>
					</div>
				</div>
			)}

			{/* edit toolbar (covers the tab strip) */}
			{ed > 0.01 && (
				<div style={{position: 'absolute', left: 0, top: 0, width: 700, height: 44, background: t.island, zIndex: 40, opacity: ed}}>
					<div style={{position: 'absolute', left: 22, top: 7, display: 'flex', alignItems: 'center', gap: 8, height: 30}}>
						<Btn glyph={''} label="Adicionar widget" />
						<Btn glyph={''} label="Restaurar padrão" />
						<span style={{fontSize: 12, color: al(t.text, 0.5), marginLeft: 4}}>Arraste para mover, cantos para redimensionar</span>
					</div>
				</div>
			)}

			{/* edit / done toggle */}
			<div style={{position: 'absolute', left: 700 - 24 - 30, top: 6, width: 30, height: 30, borderRadius: 4, zIndex: 50, background: ed > 0.5 ? t.accent : al(t.text, 0.08), display: 'grid', placeItems: 'center'}}>
				<svg width={16} height={16} viewBox="0 0 24 24" fill="none" style={{position: 'absolute', opacity: 1 - ed}}><path d="M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4" stroke={al(t.text, 0.85)} strokeWidth={2} strokeLinejoin="round" /></svg>
				<svg width={16} height={16} viewBox="0 0 24 24" fill="none" style={{position: 'absolute', opacity: ed}}><path d="M4 12.5l5 5L20 6.5" stroke={t.onAccent} strokeWidth={3} strokeLinecap="round" strokeLinejoin="round" /></svg>
			</div>
		</>
	);
};

/* ---------------- MUSIC ---------------- */
export const MusicPage: React.FC<{d: number; lyr: number; playing: boolean; prog: number}> = ({d, lyr, playing, prog}) => {
	const t = useT();
	const el = Math.floor(prog * 216), rem = 216 - el;
	const mmss = (x: number) => `${Math.floor(x / 60)}:${String(x % 60).padStart(2, '0')}`;
	const li = Math.min(LYRICS.length - 3, Math.floor(lyr));
	const fr = lyr - Math.floor(lyr);
	const frame = lyr * 7;
	const line = (i: number, st: React.CSSProperties) => <div style={{height: 'auto', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', ...st}}>{LYRICS[i]}</div>;
	void fr;
	return (
		<div style={{position: 'absolute', left: 0, top: 44, width: 700, bottom: 0}}>
			<Enter at={d} style={{position: 'absolute', left: 24, top: 8, width: 168, height: 224}}>
				<Img src={staticFile('cover.jpg')} style={{width: 168, height: 168, borderRadius: 4, objectFit: 'cover', display: 'block'}} />
				<div style={{position: 'absolute', left: 0, top: 176, width: 168, height: 40, display: 'flex', justifyContent: 'center', gap: 8}}>
					<div style={{width: 40, height: 40, display: 'grid', placeItems: 'center'}}><svg width={20} height={20} viewBox="0 0 24 24"><path d="M6 5h2v14H6zM20 5v14L9 12z" fill={t.text} /></svg></div>
					<div style={{width: 40, height: 40, borderRadius: 20, background: t.accent, display: 'grid', placeItems: 'center'}}><svg width={20} height={20} viewBox="0 0 24 24"><path d={playing ? 'M6 5h4v14H6zM14 5h4v14h-4z' : 'M8 5v14l11-7z'} fill={t.onAccent} /></svg></div>
					<div style={{width: 40, height: 40, display: 'grid', placeItems: 'center'}}><svg width={20} height={20} viewBox="0 0 24 24"><path d="M16 5h2v14h-2zM4 5l11 7L4 19z" fill={t.text} /></svg></div>
				</div>
			</Enter>
			<div style={{position: 'absolute', left: 216, top: 8, width: 460, height: 224}}>
				<Enter at={d + 4}>
					<div style={{width: 326, height: 36, fontFamily: lf(t), fontWeight: 300, fontSize: 28, lineHeight: '36px', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', color: t.text}}>Everybody Wants to Rule the World</div>
					<div style={{position: 'absolute', top: 40, fontSize: 14, color: al(t.text, 0.72)}}>Tears for Fears · Spotify</div>
					<div style={{position: 'absolute', left: 460 - 110, top: 10, width: 20, height: 16, display: 'flex', alignItems: 'flex-end', gap: 3}}>
						{[0, 1, 2, 3].map((i) => <div key={i} style={{width: 3, borderRadius: 1, background: t.accent, height: playing ? 4 + 10 * Math.abs(Math.sin(frame * 0.45 + i * 1.7 + d)) : 4}} />)}
					</div>
				</Enter>
				<Enter at={d + 8} style={{position: 'absolute', left: 0, top: 72, width: 460, height: 112}}>
					<div style={{position: 'absolute', inset: 0, display: 'flex', flexDirection: 'column', justifyContent: 'center', gap: 4}}>
						{line(li, {fontSize: 13, color: al(t.text, 0.35), height: 18, lineHeight: '18px'})}
						{line(li + 1, {fontFamily: lf(t), fontWeight: 300, fontSize: 24, color: t.text, height: 34, lineHeight: '34px'})}
						{line(li + 2, {fontSize: 14, color: al(t.text, 0.55), height: 20, lineHeight: '20px'})}
						{line(Math.min(LYRICS.length - 1, li + 3), {fontSize: 13, color: al(t.text, 0.35), height: 18, lineHeight: '18px'})}
					</div>
				</Enter>
				<Enter at={d + 12} style={{position: 'absolute', left: 0, top: 192, width: 460, height: 40}}>
					<div style={{paddingTop: 6}}><Bar v={prog} thumb /></div>
					<div style={{position: 'absolute', left: 0, top: 22, fontSize: 12, color: al(t.text, 0.72)}}>{mmss(el)}</div>
					<div style={{position: 'absolute', right: 0, top: 22, fontSize: 12, color: al(t.text, 0.72)}}>-{mmss(rem)}</div>
				</Enter>
			</div>
		</div>
	);
};

/* ---------------- TIMER ---------------- */
export const TimerPage: React.FC<{d: number; secs: number; running: boolean}> = ({d, secs, running}) => {
	const t = useT();
	const mm = String(Math.floor(secs / 60)).padStart(2, '0'), ss = String(secs % 60).padStart(2, '0');
	const zone = (n: string, tm: string, y: number, i: number) => (
		<Enter at={d + 12 + i * 5} style={{position: 'absolute', left: 0, top: y, width: 176, height: 36}}>
			<div style={{position: 'absolute', inset: 0, borderRadius: 6, boxSizing: 'border-box', background: al(t.text, 0.08), border: `1px solid ${al(t.text, 0.12)}`}}>
				<div style={{position: 'absolute', left: 10, top: 3, fontSize: 11, color: al(t.text, 0.72)}}>{n}</div>
				<div style={{position: 'absolute', left: 10, top: 15, fontFamily: lf(t), fontWeight: 300, fontSize: 16, color: t.text}}>{tm}</div>
				<svg width={9} height={9} viewBox="0 0 24 24" style={{position: 'absolute', right: 11, top: 14}}><path d="M5 5l14 14M19 5L5 19" stroke={al(t.text, 0.72)} strokeWidth={2.5} fill="none" /></svg>
			</div>
		</Enter>
	);
	return (
		<div style={{position: 'absolute', left: 0, top: 44, width: 700, bottom: 0}}>
			<Enter at={d} style={{position: 'absolute', left: 24, top: 0, width: 400, height: 260}}>
				<div style={{position: 'absolute', top: 8, left: 0}}><Segmented opts={['25 / 5', '30 / 5', 'Personalizado']} cur={0} w={330} h={32} /></div>
				<div style={{position: 'absolute', left: -4, top: 48, fontFamily: lf(t), fontWeight: 300, fontSize: 88, lineHeight: '104px', color: running ? t.green : t.text, fontVariantNumeric: 'tabular-nums', letterSpacing: -1}}>{mm}:{ss}</div>
				<div style={{position: 'absolute', left: 0, top: 160, fontSize: 14, color: al(t.text, 0.72)}}>{running ? 'Foco' : 'Pronto'}</div>
				<div style={{position: 'absolute', left: 0, top: 192, display: 'flex', gap: 8}}>
					<div style={{width: 120, height: 40, borderRadius: 6, background: t.accent, color: t.onAccent, display: 'grid', placeItems: 'center', fontWeight: 600, fontSize: 14}}>{running ? 'Pausar' : 'Iniciar'}</div>
					<div style={{width: 40, height: 40, borderRadius: 6, background: al(t.text, 0.12), display: 'grid', placeItems: 'center'}}>
						<svg width={18} height={18} viewBox="0 0 24 24" fill="none" stroke={al(t.text, 0.8)} strokeWidth={1.5}><path d="M3 12a9 9 0 1 0 3-6.7M3 4v5h5" /></svg>
					</div>
				</div>
			</Enter>
			<div style={{position: 'absolute', left: 448, top: 8, width: 1, height: 244, background: al(t.text, 0.12)}} />
			<div style={{position: 'absolute', left: 472, top: 0, width: 176, height: 260}}>
				<Enter at={d + 8}>
					<div style={{position: 'absolute', top: 8, fontSize: 14, color: al(t.text, 0.72), whiteSpace: 'nowrap'}}>Hora local</div>
					<div style={{position: 'absolute', top: 32, fontFamily: lf(t), fontWeight: 300, fontSize: 48, lineHeight: '58px', color: t.text}}>8:54</div>
				</Enter>
				{zone('Tóquio', '20:54', 100, 0)}
				{zone('Lisboa', '11:54', 140, 1)}
				<Enter at={d + 22} style={{position: 'absolute', left: 0, top: 180, width: 176, height: 32}}>
					<div style={{position: 'absolute', inset: 0, borderRadius: 6, boxSizing: 'border-box', border: `1px solid ${al(t.text, 0.2)}`, display: 'grid', placeItems: 'center', fontSize: 12, color: al(t.text, 0.72), whiteSpace: 'nowrap'}}>+  Adicionar fuso horário</div>
				</Enter>
			</div>
		</div>
	);
};

/* ---------------- CLIPBOARD ---------------- */
export const CLIPS: {x: number; y: number; w: number; h: number; kind: 'text' | 'color' | 'link' | 'image'; text: string}[] = [
	{x: 0, y: 0, w: 208, h: 100, kind: 'text', text: 'Ligar pra Ana às 18h e confirmar o almoço de sexta'},
	{x: 216, y: 0, w: 208, h: 100, kind: 'text', text: 'Reunião de design — levar as telas novas da home'},
	{x: 432, y: 0, w: 208, h: 100, kind: 'color', text: '#4CC2FF'},
	{x: 0, y: 108, w: 208, h: 100, kind: 'link', text: 'https://github.com/'},
	{x: 216, y: 108, w: 208, h: 100, kind: 'image', text: ''},
	{x: 432, y: 108, w: 208, h: 100, kind: 'text', text: 'Café, pão e leite'},
];
export const ClipPage: React.FC<{d: number; sel: number; toast: number}> = ({d, sel, toast}) => {
	const t = useT();
	return (
		<div style={{position: 'absolute', left: 0, top: 44, width: 700, bottom: 0}}>
			<Enter at={d} style={{position: 'absolute', left: 30, top: 0, width: 640, height: 40}}>
				<div style={{position: 'absolute', left: 0, top: 0, fontFamily: lf(t), fontWeight: 300, fontSize: 24, lineHeight: '40px', color: t.text}}>Clipboard</div>
				<div style={{position: 'absolute', left: 124, top: 0, fontSize: 12, lineHeight: '40px', color: al(t.text, 0.5)}}>6 itens</div>
				<div style={{position: 'absolute', right: 0, top: 4, display: 'flex', gap: 8}}>
					<Segmented opts={['3', '4', '5']} cur={0} w={96} h={32} /><Btn label="Pausar" style={{height: 32}} /><Btn label="Limpar" style={{height: 32}} />
				</div>
			</Enter>
			<div style={{position: 'absolute', left: 30, top: 54, width: 640, height: 337}}>
				{CLIPS.map((c, i) => {
					const on = sel === i;
					const fg = c.kind === 'color' ? '#04121a' : c.kind === 'link' ? t.accent : t.text;
					return (
						<Enter key={i} at={d + 6 + i * 4} style={{position: 'absolute', left: c.x, top: c.y, width: c.w, height: c.h}}>
							<div style={{position: 'absolute', inset: 0, borderRadius: 4, boxSizing: 'border-box', overflow: 'hidden', background: c.kind === 'color' ? '#4cc2ff' : t.tile, border: `1px solid ${al(t.text, 0.2)}`}}>
								{c.kind === 'image' && <Img src={staticFile('cover.jpg')} style={{width: '100%', height: '100%', objectFit: 'cover', display: 'block'}} />}
								{(c.kind === 'text' || c.kind === 'link') && <div style={{position: 'absolute', left: 10, top: 10, right: 10, bottom: 10, fontSize: 12, color: fg, overflow: 'hidden', lineHeight: 1.35}}>{c.text}</div>}
								{c.kind === 'color' && <div style={{position: 'absolute', left: 10, bottom: 10, fontSize: 12, color: fg}}>{c.text}</div>}
								{on && <div style={{position: 'absolute', inset: -1, borderRadius: 4, border: `2px solid ${t.accent}`}} />}
							</div>
						</Enter>
					);
				})}
			</div>
			<Enter at={d + 26} style={{position: 'absolute', left: 0, top: 391, width: 700, height: 52}}>
				<div style={{display: 'flex', justifyContent: 'center', gap: 8, paddingTop: 10}}>
					<Btn label="Copiar novamente" style={{height: 32, opacity: sel >= 0 ? 1 : 0.4}} />
					<Btn label="Fixar" style={{height: 32, opacity: sel >= 0 ? 1 : 0.4}} />
					<Btn label="Remover" style={{height: 32, opacity: sel >= 0 ? 1 : 0.4}} />
				</div>
			</Enter>
			{toast > 0.01 && (
				<div style={{position: 'absolute', left: 0, width: 700, top: 346, display: 'flex', justifyContent: 'center', opacity: toast, transform: `translateY(${(1 - toast) * 10}px)`, zIndex: 20}}>
					<div style={{display: 'flex', alignItems: 'center', gap: 10, height: 36, padding: '0 16px 0 10px', borderRadius: 18, background: t.light ? '#fff' : '#2b2b2b', boxShadow: `0 8px 24px rgba(0,0,0,.4), 0 0 0 1px ${al(t.text, 0.18)}`, fontSize: 13, color: t.text, whiteSpace: 'nowrap'}}>
						<div style={{width: 20, height: 20, borderRadius: 10, background: t.green, display: 'grid', placeItems: 'center'}}><svg width={12} height={12} viewBox="0 0 24 24"><path d="M4 12.5l5 5L20 6.5" stroke="#04121a" strokeWidth={3.4} fill="none" strokeLinecap="round" strokeLinejoin="round" /></svg></div>
						Copiado para a área de transferência
					</div>
				</div>
			)}
		</div>
	);
};

/* ---------------- CONTROLS ---------------- */
const Card: React.FC<{style: React.CSSProperties; children?: React.ReactNode}> = ({style, children}) => {
	const t = useT();
	return <div style={{position: 'absolute', borderRadius: 6, background: t.tile, ...style}}>{children}</div>;
};
export const ControlsPage: React.FC<{d: number; vol: number; dark: boolean; keep: boolean; f: number}> = ({d, vol, dark, keep, f}) => {
	const t = useT();
	const wob = (a: number, p: number, s: number) => clamp01(a + Math.sin(f / p + s) * 0.03);
	const stat = (i: number, x: number, w: number, label: string, value: string, detail: string, frac: number) => (
		<Enter key={label} at={d + 6 + i * 3} style={{position: 'absolute', left: x, top: 80, width: w, height: 92}}>
			<Card style={{inset: 0}}>
				{frac >= 0 && <div style={{position: 'absolute', left: 12, right: 12, bottom: 9, height: 3, background: al(t.text, 0.2)}}><div style={{width: `${frac * 100}%`, height: '100%', background: frac > 0.9 ? t.pink : t.accent}} /></div>}
				<div style={{position: 'absolute', left: 12, top: 12, fontSize: 12, color: al(t.text, 0.72)}}>{label}</div>
				<div style={{position: 'absolute', left: 12, top: 28, fontFamily: lf(t), fontWeight: 300, fontSize: label === 'Rede' ? 18 : 22, lineHeight: '32px', color: t.text, whiteSpace: 'nowrap'}}>{value}</div>
				<div style={{position: 'absolute', left: 12, top: 60, fontSize: 12, color: al(t.text, 0.5), whiteSpace: 'nowrap'}}>{detail}</div>
			</Card>
		</Enter>
	);
	const cpu = wob(0.18, 7, 0), ram = wob(0.54, 11, 2), gpu = wob(0.12, 9, 4), dsk = 0.61;
	const sw = (668 - 32) / 5;
	const tog = (i: number, g: string, label: string, on: boolean, tint?: string) => (
		<Enter key={label} at={d + 14 + i * 3} style={{position: 'absolute', left: i * (161 + 8), top: 180, width: 161, height: 56}}>
			<Card style={{inset: 0, background: on ? tint ?? t.accent : t.tile}}>
				<div style={{position: 'absolute', left: 12, top: 16}}><G c={g} s={20} color={on ? t.onAccent : t.text} /></div>
				<div style={{position: 'absolute', left: 46, top: 9, fontSize: 12, color: on ? al(t.onAccent, 0.8) : al(t.text, 0.72), whiteSpace: 'nowrap'}}>{label}</div>
				<div style={{position: 'absolute', left: 46, top: 26, fontSize: 16, fontWeight: on ? 600 : 300, color: on ? t.onAccent : t.text}}>{on ? 'Ligado' : 'Desligado'}</div>
			</Card>
		</Enter>
	);
	const tools: [string, string][] = [['', 'Captura'], ['', 'Gravar tela'], ['', 'Print Screen'], ['', 'Bloquear PC'], ['', 'Ajustes'], ['', 'Gerenciador'], ['', 'Esvaziar lixeira']];
	const tw = (668 - 6 * 8) / 7;
	return (
		<div style={{position: 'absolute', left: 16, top: 50, width: 668, height: 356}}>
			<Enter at={d} style={{position: 'absolute', left: 0, top: 0, width: 468, height: 72}}>
				<Card style={{inset: 0}}>
					<div style={{position: 'absolute', left: 12, top: 20, width: 32, height: 32, display: 'grid', placeItems: 'center'}}><G c={''} s={18} /></div>
					<div style={{position: 'absolute', left: 52, top: 20, height: 32, lineHeight: '32px', fontSize: 12, color: al(t.text, 0.72)}}>Volume</div>
					<div style={{position: 'absolute', left: 148, width: 260, top: 34}}><Bar v={vol} thumb /></div>
					<div style={{position: 'absolute', left: 416, top: 20, width: 40, height: 32, lineHeight: '32px', textAlign: 'right', fontSize: 12, fontWeight: 600, color: t.text}}>{Math.round(vol * 100)}%</div>
				</Card>
			</Enter>
			<Enter at={d + 3} style={{position: 'absolute', left: 476, top: 0, width: 176, height: 72}}>
				<Card style={{inset: 0}}>
					<div style={{position: 'absolute', left: 12, top: 22}}><G c={''} s={24} /></div>
					<div style={{position: 'absolute', left: 50, top: 10, fontSize: 12, color: al(t.text, 0.72)}}>Bateria</div>
					<div style={{position: 'absolute', left: 50, top: 24, fontFamily: lf(t), fontWeight: 300, fontSize: 22, color: t.text, lineHeight: '30px'}}>82%</div>
					<div style={{position: 'absolute', left: 12, right: 12, bottom: 12, height: 3, background: al(t.text, 0.2)}}><div style={{width: '82%', height: '100%', background: t.accent}} /></div>
				</Card>
			</Enter>
			{stat(0, 0, sw, 'CPU', `${Math.round(cpu * 100)}%`, '', cpu)}
			{stat(1, (sw + 8), sw, 'RAM', `${Math.round(ram * 100)}%`, '8,6 GB', ram)}
			{stat(2, 2 * (sw + 8), sw, 'GPU', `${Math.round(gpu * 100)}%`, '', gpu)}
			{stat(3, 3 * (sw + 8), sw, 'Disco C:', `${Math.round(dsk * 100)}%`, '412 GB', dsk)}
			{stat(4, 4 * (sw + 8), sw, 'Rede', `↓ ${(1.1 + 0.4 * Math.sin(f / 8)).toFixed(1).replace('.', ',')} MB/s`, '↑ 84 KB/s', -1)}
			{tog(0, dark ? '' : '', 'Modo escuro', dark)}
			{tog(1, '', 'Manter ativo', keep, t.green)}
			{tog(2, '', 'Bluetooth', true)}
			{tog(3, '', 'Wi-Fi', true)}
			{tools.map(([g, l], i) => (
				<Enter key={l} at={d + 22 + i * 2} style={{position: 'absolute', left: i * (tw + 8), top: 244, width: tw, height: 112}}>
					<Card style={{inset: 0}}>
						<div style={{position: 'absolute', left: 0, right: 0, top: 36, textAlign: 'center', height: 22}}><G c={g} s={18} /></div>
						<div style={{position: 'absolute', left: 4, right: 4, top: 60, textAlign: 'center', fontSize: 12, color: t.text, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis'}}>{l}</div>
					</Card>
				</Enter>
			))}
		</div>
	);
};

/* ---------------- SETTINGS · APARÊNCIA ---------------- */
export const THEMES: {l: string; bg: string; ink: string; ac: string}[] = [
	{l: 'Escuro', bg: '#000000', ink: '#ffffff', ac: '#4cc2ff'},
	{l: 'Claro', bg: '#f6f6f8', ink: '#14151a', ac: '#4cc2ff'},
	{l: 'Seguir o Windows', bg: '#7a7a80', ink: '#ffffff', ac: '#ffffff'},
	{l: 'Meia-noite', bg: '#0b1230', ink: '#e8ecff', ac: '#7aa2ff'},
	{l: 'Grafite', bg: '#26282c', ink: '#f0f0f2', ac: '#b8c0d0'},
	{l: 'Sakura', bg: '#fbe3ec', ink: '#3a1a28', ac: '#e0517f'},
	{l: 'Terminal', bg: '#030d06', ink: '#8affa8', ac: '#33ff77'},
	{l: 'Personalizado', bg: '#2b2f3a', ink: '#ffffff', ac: '#4cc2ff'},
];
export const FONTLIST = ['Segoe UI', 'Segoe UI Variable', 'Georgia', 'Consolas', 'Cascadia Code', 'Calibri', 'Candara'];
const Sec: React.FC<{text: string; right?: string}> = ({text, right}) => {
	const t = useT();
	return (
		<>
			<div style={{position: 'absolute', left: 0, top: 0, fontSize: 13, fontWeight: 600, color: t.text}}>{text}</div>
			<div style={{position: 'absolute', right: 0, top: 3, fontSize: 12, color: t.accent}}>{right ?? 'Redefinir'}</div>
		</>
	);
};
const LSlider: React.FC<{y: number; label: string; v: number; suffix: string; pos: number}> = ({y, label, v, suffix, pos}) => {
	const t = useT();
	return (
		<div style={{position: 'absolute', left: 0, right: 0, top: y, height: 40}}>
			<div style={{fontSize: 12, color: al(t.text, 0.72)}}>{label}</div>
			<div style={{position: 'absolute', right: 0, top: 0, fontSize: 12, fontWeight: 600, color: t.text}}>{v}{suffix}</div>
			<div style={{position: 'absolute', left: 0, right: 0, top: 26}}><Bar v={pos} thumb /></div>
		</div>
	);
};
export const AppearancePage: React.FC<{d: number; theme: number; fontOpen: number; fontName: string}> = ({d, theme, fontOpen, fontName}) => {
	const t = useT();
	const cw = (700 - 44 - 48) / 3;
	const Fld: React.FC<{y: number; text: string}> = ({y, text}) => <div style={{position: 'absolute', left: 0, top: y, fontSize: 12, color: al(t.text, 0.72)}}>{text}</div>;
	return (
		<div style={{position: 'absolute', left: 0, top: 44, width: 700, bottom: 0}}>
			{/* settings sub-tabs */}
			<div style={{position: 'absolute', left: 22, top: 0, display: 'flex', gap: 20, fontFamily: lf(t), fontWeight: 300, fontSize: 17, lineHeight: '28px', height: 28}}>
				{['Geral', 'Aparência', 'Ações', 'Extras'].map((n, i) => (
					<div key={n} style={{position: 'relative', color: al(t.text, i === 1 ? 1 : 0.45)}}>{n}{i === 1 && <div style={{position: 'absolute', left: 0, right: 0, bottom: 0, height: 2, background: t.accent}} />}</div>
				))}
			</div>
			<div style={{position: 'absolute', left: 0, top: 44, width: 700, bottom: 0}}>
				<Enter at={d} style={{position: 'absolute', left: 22, top: 0, width: 656, height: 54}}>
					<div style={{position: 'absolute', inset: 0, borderRadius: 8, background: '#4a505c', overflow: 'hidden'}}>
						<div style={{position: 'absolute', left: (656 - 210) / 2, top: 0, width: 210, height: 44, background: t.island, borderRadius: '0 0 12px 12px', overflow: 'hidden'}}>
							<div style={{position: 'absolute', left: 10, top: 6, display: 'flex', gap: 9, fontSize: 8, color: al(t.text, 0.5)}}>{['Início', 'Música', 'Timer'].map((n) => <span key={n}>{n}</span>)}<span style={{color: t.accent, fontWeight: 700}}>Ajustes</span></div>
							<div style={{position: 'absolute', left: 10, top: 22, width: 84, height: 5, borderRadius: 2, background: t.tile}} />
							<div style={{position: 'absolute', left: 10, top: 31, width: 52, height: 5, borderRadius: 2, background: t.accent}} />
							<div style={{position: 'absolute', right: 12, top: 21, fontSize: 12, color: t.text}}>12:34</div>
						</div>
					</div>
				</Enter>
				<div style={{position: 'absolute', left: 22, top: 62, width: 656, height: 316}}>
					{/* col 1 */}
					<Enter at={d + 4} style={{position: 'absolute', left: 0, top: 0, width: cw, height: 316}}>
						<Sec text="Tema" />
						{THEMES.map((th, i) => {
							const on = i === theme;
							return (
								<div key={th.l} style={{position: 'absolute', left: (i % 2) * (cw / 2 + 3), top: 40 + Math.floor(i / 2) * 50, width: cw / 2 - 3, height: 44, borderRadius: 6, boxSizing: 'border-box', background: th.bg, border: `2px solid ${on ? t.accent : al(t.text, 0.14)}`}}>
									<div style={{position: 'absolute', left: 6, top: 6, width: 14, height: 4, background: th.ac}} />
									<div style={{position: 'absolute', left: 24, top: 6, width: 14, height: 4, background: al(th.ink, 0.5)}} />
									<div style={{position: 'absolute', left: 6, bottom: 3, right: 6, fontSize: 11, color: th.ink, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis'}}>{th.l}</div>
								</div>
							);
						})}
						<Fld y={248} text="Cor de destaque (hex)" />
						<div style={{position: 'absolute', left: 0, right: 0, top: 274, height: 32, borderRadius: 6, background: al(t.text, 0.08), fontSize: 12, color: al(t.text, 0.4), lineHeight: '32px', paddingLeft: 10, boxSizing: 'border-box'}}>#4cc2ff</div>
					</Enter>
					{/* col 2 */}
					<Enter at={d + 8} style={{position: 'absolute', left: cw + 24, top: 0, width: cw, height: 316}}>
						<Sec text="Exibição" />
						<div style={{position: 'absolute', left: 0, right: 0, top: 40}}><Segmented opts={['Borda', 'Notch', 'Ilha', 'Oculto']} cur={0} w={cw} h={30} /></div>
						<Fld y={78} text="Posição" />
						<div style={{position: 'absolute', left: 0, right: 0, top: 98}}><Segmented opts={['Esquerda', 'Centro', 'Direita']} cur={1} w={cw} h={30} /></div>
						<LSlider y={140} label="Deslocamento horizontal" v={0} suffix=" px" pos={0.5} />
						<LSlider y={186} label="Margem superior" v={0} suffix=" px" pos={0} />
						<LSlider y={232} label="Largura fechada" v={200} suffix=" px" pos={0.4} />
					</Enter>
					{/* col 3 */}
					<Enter at={d + 12} style={{position: 'absolute', left: 2 * (cw + 24), top: 0, width: cw, height: 316}}>
						<Sec text="Estilo" />
						<LSlider y={40} label="Largura" v={100} suffix=" %" pos={0} />
						<LSlider y={86} label="Raio dos cantos" v={24} suffix=" px" pos={0.5} />
						<Fld y={132} text="Animação" />
						<div style={{position: 'absolute', left: 0, right: 0, top: 152}}><Segmented opts={['Mola', 'Suave', 'Rápida', 'Nenhuma']} cur={0} w={cw} h={30} /></div>
						<LSlider y={192} label="Velocidade da animação" v={100} suffix=" %" pos={0.33} />
						<Fld y={238} text="Fonte" />
						<div style={{position: 'absolute', left: 0, right: 0, top: 256, height: 40, borderRadius: 6, background: al(t.text, 0.08)}}>
							<div style={{position: 'absolute', left: 12, top: 0, lineHeight: '40px', fontSize: 20, fontFamily: `"${fontName}"`, color: t.text}}>Aa</div>
							<div style={{position: 'absolute', left: 52, top: 0, lineHeight: '40px', fontSize: 13, color: al(t.text, 0.72), fontFamily: `"${fontName}"`}}>{fontName}</div>
							<svg width={10} height={8} viewBox="0 0 10 8" style={{position: 'absolute', right: 14, top: 16}}><path d={fontOpen > 0.5 ? 'M1 6l4-4 4 4' : 'M1 2l4 4 4-4'} stroke={al(t.text, 0.72)} strokeWidth={1.5} fill="none" /></svg>
							{fontOpen > 0.01 && (
								<div style={{position: 'absolute', left: 0, top: -258 + (1 - fontOpen) * 10, width: cw, height: 250, borderRadius: 6, boxSizing: 'border-box', background: t.island, border: `1px solid ${al(t.text, 0.25)}`, overflow: 'hidden', opacity: fontOpen, zIndex: 40}}>
									<div style={{position: 'absolute', left: 6, top: 6, right: 6, height: 30, borderRadius: 4, background: al(t.text, 0.12), fontSize: 13, color: al(t.text, 0.5), lineHeight: '30px', paddingLeft: 30}}>Buscar fontes</div>
									<div style={{position: 'absolute', left: 0, right: 0, top: 42}}>
										{FONTLIST.map((n, i) => {
											const sel = n === fontName;
											return (
												<div key={n} style={{position: 'absolute', left: 0, right: 0, top: i * 40, height: 40, background: sel ? t.accent : 'transparent'}}>
													<div style={{position: 'absolute', left: 12, lineHeight: '40px', fontSize: 20, fontFamily: `"${n}"`, color: sel ? t.onAccent : t.text}}>Aa</div>
													<div style={{position: 'absolute', left: 52, lineHeight: '40px', fontSize: 13, fontFamily: `"${n}"`, color: sel ? t.onAccent : al(t.text, 0.72)}}>{n}</div>
												</div>
											);
										})}
									</div>
								</div>
							)}
						</div>
					</Enter>
				</div>
				<Enter at={d + 16} style={{position: 'absolute', left: 22, top: 62 + 316 + 16, width: 656, height: 118}}>
					<div style={{position: 'absolute', left: 0, top: 0, fontSize: 13, fontWeight: 600, color: t.text}}>Barras de estatísticas</div>
					<div style={{position: 'absolute', left: 0, top: 28, fontSize: 12, color: al(t.text, 0.5)}}>Como as porcentagens são desenhadas: CPU, bateria, progresso da música</div>
					{['Linha', 'Preenchimento', 'Segmentos'].map((n, i) => (
						<div key={n} style={{position: 'absolute', left: i * ((656 - 16) / 3 + 8), top: 54, width: (656 - 16) / 3, height: 64, borderRadius: 6, boxSizing: 'border-box', background: al(t.text, 0.08), border: i === 0 ? `2px solid ${t.accent}` : `1px solid ${al(t.text, 0.2)}`}}>
							<div style={{position: 'absolute', left: 12, top: 9, fontFamily: lf(t), fontWeight: 300, fontSize: 16, color: t.text}}>62%</div>
							<div style={{position: 'absolute', left: 12, top: 30, fontSize: 11, color: i === 0 ? t.accent : al(t.text, 0.72)}}>{n}</div>
							<div style={{position: 'absolute', left: 12, right: 12, bottom: 11, height: 3, background: al(t.text, 0.2)}}><div style={{width: '62%', height: '100%', background: t.accent}} /></div>
						</div>
					))}
				</Enter>
			</div>
		</div>
	);
};
export {REG_FONT};
