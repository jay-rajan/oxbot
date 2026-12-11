// Pages as homes send them, for the List page's tests (and a look at
// them): each list-like bot the List page must look right for. "Today"
// in them is Friday 2026-12-11.
import type { Page } from "./page";

export const TODAY = "2026-12-11";

/** Plan steps with dates (as a new home sends `plan`), and a few list items on a tab beside them. */
export const mathStudy: Page = {
  layout: "plan",
  title: "Math Study Planner",
  subtitle: "AMC 8 on Jan 21 · Sam",
  badge: { text: "Next: Decimals practice", tone: "ok" },
  days: {
    "2026-12-09": { items: [{ id: "s1", title: "Fractions review", sub: "Chapter 2 · 20 problems", check: true, done: true }] },
    "2026-12-10": { items: [{ id: "s2", title: "Geometry: angles", sub: "Khan Academy unit 4", check: true, done: false }] },
    "2026-12-11": { items: [{ id: "s3", title: "Decimals practice", time: "16:00", sub: "30 min", check: true, done: false }] },
    "2026-12-12": { items: [{ id: "s4", title: "AMC 8 practice test 1", sub: "40 min, timed", check: true, done: false }] },
    "2026-12-14": { items: [{ id: "s5", title: "Ratios and rates", check: true, done: false }] },
    "2026-12-21": { items: [{ id: "s6", title: "Percent problems", check: true, done: false }] },
    "2027-01-05": { items: [{ id: "s7", title: "Full mock test", check: true, done: false }] },
  },
  progress: { label: "Done", done: 1, total: 7 },
  tabs: [
    {
      label: "Resources",
      sections: [
        {
          items: [
            { id: "r1", title: "AMC 8 past papers", link: "https://www.maa.org/amc8" },
            { id: "r2", title: "Khan Academy: ratios", link: "https://www.khanacademy.org/math/ratios" },
          ],
        },
      ],
    },
  ],
};

/** Films on lists (the checklist layout the Movie Finder keeps), with posters. */
export const movies: Page = {
  layout: "checklist",
  title: "Friday Family Movie Finder",
  subtitle: "Movie night: Fridays · kids 7 and 11",
  sections: [
    {
      title: "To watch",
      items: [
        { id: "m1", title: "Paddington 2 (2017)", sub: "1h 43m · PG · Netflix", tag: "IMDb 7.8", link: "https://www.imdb.com/title/tt4468740/", check: true, done: false, image: "https://img.example/paddington.jpg" },
        { id: "m2", title: "The Mitchells vs the Machines (2021)", sub: "1h 54m · PG · Netflix", tag: "IMDb 7.6", check: true, done: false, image: "https://img.example/mitchells.jpg" },
        { id: "m3", title: "Wallace & Gromit: Vengeance Most Fowl (2024)", sub: "1h 19m · PG · Netflix", tag: "IMDb 7.9", check: true, done: false },
      ],
    },
    {
      title: "Watched",
      items: [{ id: "m4", title: "Up (2009)", sub: "1h 36m · PG · Disney+", tag: "IMDb 8.3", check: true, done: true, image: "https://img.example/up.jpg" }],
    },
    { title: "Passed", items: [{ id: "m5", title: "Jumanji (1995)", sub: "Too scary for the 7-year-old", tag: "passed" }] },
  ],
  progress: { label: "Done", done: 1, total: 4 },
};

/** A plain to-do list. */
export const todo: Page = {
  layout: "checklist",
  title: "To-do",
  sections: [
    {
      items: [
        { id: "t1", title: "Book the dentist", check: true, done: false },
        { id: "t2", title: "Return library books", check: true, done: true },
        { id: "t3", title: "Renew passport", check: true, done: false },
      ],
    },
  ],
  progress: { label: "Done", done: 1, total: 3 },
};

/** Claims, each a to-do with its date and notes (a new home sends `due`). */
export const claims: Page = {
  layout: "cards",
  title: "RBC Insurance Claims",
  subtitle: "Group benefits · 2026",
  sections: [
    {
      items: [
        { id: "c1", title: "Physio, Dec 2", sub: "$120 · receipt uploaded, waiting on RBC", time: "Wed, Dec 2", due: "2026-12-02", tag: "submitted", check: true, done: false },
        { id: "c2", title: "Massage, Dec 9", sub: "$95 · needs the doctor's note", time: "Fri, Dec 11", due: "2026-12-11", check: true, done: false },
        { id: "c3", title: "Dentist cleaning", sub: "$240 · file within 90 days", time: "Thu, Dec 17, 9:00 AM", due: "2026-12-17T09:00", check: true, done: false },
        { id: "c4", title: "Glasses", sub: "$310 · paid Nov 28", time: "Fri, Nov 20", due: "2026-11-20", tag: "paid", check: true, done: true },
        { id: "c5", title: "Ask HR about the dental maximum", check: true, done: false },
      ],
    },
  ],
  progress: { label: "Done", done: 1, total: 5 },
};

/** A study plan kept as named weeks (not dates), with progress. */
export const divitStudy: Page = {
  layout: "plan",
  title: "Divit Study Planner",
  subtitle: "Grade 6 · science fair Feb 12",
  days: {
    "Week 1": { items: [{ id: "d1", title: "Pick the question", check: true, done: true }, { id: "d2", title: "Read 3 sources", check: true, done: false }] },
    "Week 2": { items: [{ id: "d3", title: "Plan the experiment", check: true, done: false }, { id: "d4", title: "Buy the materials", check: true, done: false }] },
  },
  progress: { label: "Done", done: 1, total: 4 },
};

/** A road map: dated steps toward a goal, several done. */
export const roadMap: Page = {
  layout: "plan",
  title: "Road Map for Oxbot",
  subtitle: "To the App Store",
  badge: { text: "Next: TestFlight 1.0.9", tone: "ok" },
  days: {
    "2026-11-30": { items: [{ id: "o1", title: "App Store submission", check: true, done: true }] },
    "2026-12-07": { items: [{ id: "o2", title: "Android closed testing", check: true, done: true }] },
    "2026-12-11": { items: [{ id: "o3", title: "One List page in the app", check: true, done: false }] },
    "2026-12-15": { items: [{ id: "o4", title: "TestFlight 1.0.9", check: true, done: false }] },
    "2026-12-23": { items: [{ id: "o5", title: "AI on Vertex", check: true, done: false }] },
  },
  progress: { label: "Done", done: 2, total: 5 },
};
