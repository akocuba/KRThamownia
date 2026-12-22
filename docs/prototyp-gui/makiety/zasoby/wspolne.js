/* Wspolne dla trzech makiet: te same dane i ten sam uklad wartosci, rozny jest tylko wyglad. */
const NAZWA_STANU = location.hash.slice(1) in DANE.stany ? location.hash.slice(1) : "trwa";
const STAN = DANE.stany[NAZWA_STANU];
addEventListener("hashchange", () => location.reload());

const liczba = (x, miejsca) => x == null ? "—" :
  x.toFixed(miejsca).replace(".", ",").replace(/\B(?=(\d{3})+(?!\d))/g, "\u202f");

const TEKSTY = {
  stan: STAN.nazwa, opis: STAN.opis, polaczenie: STAN.polaczenie, port: DANE.port,
  ramie: liczba(DANE.ramie_m, 2), swiezosc: STAN.swiezosc, zapis: STAN.zapis, zapisOpis: STAN.zapis_opis,
  przyciskPortu: STAN.polaczony ? "Rozłącz" : "Połącz",
  ramieOpis: STAN.ramie_blokada ? "zablokowane do końca pomiaru" : "do zmiany przed Startem",
  rpm: liczba(STAN.odczyty.rpm, 0), moment: liczba(STAN.odczyty.moment_nm, 1), moc: liczba(STAN.odczyty.moc_km, 1),
  rpmOstatnie: ostatnie("rpm", 0, "RPM"), momentOstatnie: ostatnie("moment_nm", 1, "N·m"), mocOstatnie: ostatnie("moc_km", 1, "KM"),
};
function ostatnie(pole, miejsca, jednostka) {
  return STAN.odczyty[pole] == null && STAN.ostatnie ? `ostatnio ${liczba(STAN.ostatnie[pole], miejsca)} ${jednostka}` : "";
}

function wypelnij() {
  document.body.dataset.stan = NAZWA_STANU;
  for (const el of document.querySelectorAll("[data-t]")) el.textContent = TEKSTY[el.dataset.t];
  for (const el of document.querySelectorAll("[data-brak]")) el.classList.toggle("brak", STAN.odczyty[el.dataset.brak] == null);
  document.querySelector("#start").disabled = !STAN.start;
  document.querySelector("#stop").disabled = !STAN.stop;
  document.querySelector("#port").disabled = STAN.polaczony;
  document.querySelector("#ramie").disabled = STAN.ramie_blokada;
  document.querySelector("#ramie").value = TEKSTY.ramie;
  document.querySelector("#port").innerHTML = DANE.porty.map(p => `<option${p === DANE.port ? " selected" : ""}>${p}</option>`).join("");
}

/* Kawalki krzywej. Luka w czasie przerywa linie, bez dorysowywania brakujacych probek. */
function odcinki() {
  const wynik = [[]];
  DANE.probki.slice(0, STAN.liczba_probek).forEach((p, i, a) => {
    if (i && p.czas_s - a[i - 1].czas_s > .3) wynik.push([]);
    wynik.at(-1).push(p);
  });
  return wynik.filter(o => o.length);
}

/* s: {tlo, siatka, tekst, moment, moc, grubosc, czcionka, kropki, luka} */
function wykres(svg, s) {
  const W = svg.clientWidth, H = svg.clientHeight, r = parseFloat(getComputedStyle(document.documentElement).fontSize);
  const L = 3.4 * r, P = 3.4 * r, G = 2.6 * r, D = 3.3 * r, xMax = DANE.os_rpm_max, yMax = DANE.os_wartosc_max;
  const x = v => L + v / xMax * (W - L - P), y = v => H - D - v / yMax * (H - G - D);
  const t = (tx, X, Y, a = "middle", kol = s.tekst, waga = 400) =>
    `<text x="${X}" y="${Y}" text-anchor="${a}" fill="${kol}" font-size="${r}" font-weight="${waga}">${tx}</text>`;
  let h = `<defs><pattern id="kreski" width="${.7*r}" height="${.7*r}" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="${.16*r}" height="${.7*r}" fill="${s.luka}"/></pattern></defs>`;
  for (let v = 0; v <= yMax; v += 5) h += `<line x1="${x(0)}" x2="${x(xMax)}" y1="${y(v)}" y2="${y(v)}" stroke="${s.siatka}" stroke-width="${v ? .06*r : .12*r}"/>`
    + (v % 10 ? "" : t(v, L - .6*r, y(v) + .35*r, "end") + t(v, W - P + .6*r, y(v) + .35*r, "start"));
  for (let v = 0; v <= xMax; v += 2000) h += `<line x1="${x(v)}" x2="${x(v)}" y1="${y(0)}" y2="${y(yMax)}" stroke="${s.siatka}" stroke-width="${.06*r}"/>` + t(liczba(v, 0), x(v), H - D + 1.4*r);
  h += t("Moment [N·m]", x(0) - 2.8*r, 1.3*r, "start") + t("Moc [KM]", W - .4*r, 1.3*r, "end") + t("RPM", x(xMax / 2), H - .4*r);
  for (const [a, b] of STAN.luki) h += `<rect x="${x(a)}" width="${x(b) - x(a)}" y="${y(yMax)}" height="${y(0) - y(yMax)}" fill="url(#kreski)"/>`
    + t("brak danych", x((a + b) / 2), y(yMax) - .5*r, "middle", s.tekst);
  const o = odcinki();
  for (const [pole, kol, nazwa] of [["moment_nm", s.moment, "Moment"], ["moc_km", s.moc, "Moc"]]) {
    for (const k of o) h += `<polyline fill="none" stroke="${kol}" stroke-width="${s.grubosc*r}" stroke-linejoin="round" points="${k.map(p => x(p.rpm) + "," + y(p[pole])).join(" ")}"/>`;
    if (!o.length) continue;
    const e = o.at(-1).at(-1), n = o[0][Math.min(17, o[0].length - 1)];
    h += `<circle cx="${x(e.rpm)}" cy="${y(e[pole])}" r="${.36*r}" fill="${kol}" stroke="${s.tlo}" stroke-width="${.14*r}"/>`;
    h += pole === "moment_nm" ? t(nazwa, x(n.rpm), y(n[pole]) - 1.1*r, "end", s.tekst, 700) : t(nazwa, x(n.rpm) + .9*r, y(n[pole]) + 1.3*r, "start", s.tekst, 700);
  }
  if (!o.length) h += t("Krzywe pojawią się po naciśnięciu Start.", x(xMax / 2), y(yMax / 2), "middle", s.tekst);
  svg.innerHTML = h;
}
