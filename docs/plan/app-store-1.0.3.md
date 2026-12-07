# Oxbot Family 1.0.3 — App Store hand-off

For the session releasing 1.0.3. Code is on `family-home-polish` (pushed). Phone
version is already 1.0.3 (commit 2393c7a). 1.0.2 (build 1.4) is live, approved
2026-12-02, app id 6841252254.

## Before submitting

- The cloud homes must run this release first. The app sends new fields
  (home country, photo thumbnails) and reads `max_people`; an old home ignores
  them, so these features stay off until the home is updated. Release the home
  image, then run refresh_homes (see AGENTS.md).
- Calorie tracking: the listing below names it. It's backed by the Calorie
  Tracker bot (log rows, daily totals, the ring against a target, commit
  e60a236). Make sure a screenshot shows it, or drop "calorie" from the
  keywords and description.
- EU: 27 EU countries show "Trader Status Not Provided" in App Store Connect →
  Business. The app isn't sold there until it's set. Optional.

## What's New in This Version (paste as is)

```
- One + to add anything: Calendar, Meal Plan, Groceries and Records each have a red + that opens a full page.
- Groceries can fill themselves: type "everything for tacos for 4", or tap "What this week's meals need".
- Photos in chat: attach a picture, add a caption, and everyone sees it in the conversation.
- Bot pages have the same message bar as the chat, with Camera, Photos and Files.
- Pick your home's country: bots use its money, units, holidays and school year.
- Bots ask fewer questions: they know your family and assume sensible defaults.
- Weeks start on Sunday, or Monday if you prefer.
- Explore is easier to find, and the tour shows it.
- A cleaner sidebar on phones, smoother screen changes, and fixes.
```

## Discovery: searchable fields (only change with a new version)

Apple searches the name, subtitle and keywords field only, not the
description. It combines words across the three.

| Field | Text | Length |
|---|---|---|
| Name | `Oxbot: All-in-One Family App` | 28/30 |
| Subtitle | `Meal, Trip & Study Planner` | 26/30 |
| Keywords | `calorie,tracker,grocery,list,homework,travel,vacation,kids,school,calendar,organizer,ai,assistant` | 97/100 |

Matches: family app, all in one family app, family organizer, meal planner,
calorie tracker, grocery list, trip/travel/vacation planner, study/homework/
school planner, family calendar, AI assistant. Don't repeat name or subtitle
words in keywords; commas, no spaces.

Today: name "Oxbot Family", subtitle "Family calendar and groceries", keywords
field is 90/100 used (contents unchecked).

## Promotional text (can change any time, no review)

```
One app for the whole family: meal plans, calorie tracking, groceries, trips, study plans and a shared calendar, plus AI bots that automate whatever else you need.
```
(163/170)

## Description

```
Oxbot is the complete family app. Everything your family plans, tracks and shares lives in one place, on everyone's phone, with AI that takes care of the busywork.

MEALS AND CALORIES
Plan the week's dinners, snap a photo to log a meal, and keep an eye on calories. Whatever's missing goes straight onto the grocery list.

GROCERIES
One shared list for the whole family. Type what you need, or let the bots add what this week's meals need. Tick things off in the store.

TRIPS
Tell the Trip Planner where and when. It builds the itinerary for everyone coming and updates it when plans change.

STUDY AND HOMEWORK
A week-by-week study plan for each child, built around their tests and school calendar.

FAMILY CALENDAR
Everyone's events in one calendar, with weeks that start the way your family likes.

AUTOMATE ANYTHING
Pick a ready-made bot from Explore or describe your own: chores, bills, appointments, birthdays. Bots already know your family and your country, assume sensible defaults and ask only when they really need to.

RECORDS
Important papers and files: snap a photo or pick a file, and it's filed by what it is, when and who it's about. Private and easy to find.

PRIVATE BY DESIGN
Each family gets its own private computer in the cloud, encrypted with the family's own key. Parents stay in charge of children's accounts.

FREE TO START
The Family Planner is free for up to 4 people: calendar, meals, groceries and records. Premium adds AI bots and room for up to 6.

Terms: https://laughtr.ai/oxbot/terms
Privacy: https://laughtr.ai/oxbot/privacy
```

## Screenshots (order tells the story)

1. "The complete family app": meals, trips, study and groceries together.
2. Meal plan + the Calorie Tracker's day.
3. Groceries, with Add to Groceries open.
4. A trip plan.
5. A study plan.
6. Explore / make your own bot.
7. Privacy.

Then four custom product pages (Meals & Calories, Trips, Study, Groceries),
each opening on its own screenshot and assigned to its keywords (App Store
Connect → Custom Product Pages). A search for "trip planner" then lands on the
trip page.

## Plan limits (new in this release; say it the same way everywhere)

- Family Planner (free): up to 4 people, no AI.
- Premium: up to 6 people, AI bots.
