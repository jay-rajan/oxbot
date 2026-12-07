import { describe, expect, it } from "vitest";
import type { GroceryInfo, MealInfo } from "../net/protocol";
import { byAisle, byDaySlot, chatRecipe, recipeLink, splitChatRecipe, writtenRecipe } from "./meals";

const meal = (id: number, day: string, slot: string, title: string): MealInfo => ({
  id,
  meal: { day, slot, title, notes: "", people: [] },
  made_by: "",
});
const item = (id: number, name: string, aisle: string, done = false): GroceryInfo => ({
  id,
  item: { name, qty: "", aisle },
  done,
  for_meal: "",
  added_by: "",
});

describe("meal plan", () => {
  it("lays the week out by day and meal", () => {
    const m = byDaySlot([meal(1, "2026-11-18", "dinner", "Tacos"), meal(2, "2026-11-18", "breakfast", "Oatmeal"), meal(3, "2026-11-18", "dinner", "Salad")]);
    expect(m.get("2026-11-18")?.dinner.map((x) => x.meal.title)).toEqual(["Tacos", "Salad"]);
    expect(m.get("2026-11-18")?.breakfast.map((x) => x.id)).toEqual([2]);
    expect(m.get("2026-11-19")).toBeUndefined();
  });

  it("groups by aisle, Other last; a ticked item stays in its aisle, after the rest", () => {
    const g = byAisle([item(4, "Eggs", "Dairy", true), item(1, "Milk", "Dairy"), item(2, "Foil", ""), item(3, "Apples", "Produce")]);
    expect(g.aisles.map(([a, l]) => [a, l.map((x) => x.item.name)])).toEqual([
      ["Dairy", ["Milk", "Eggs"]],
      ["Produce", ["Apples"]],
      ["Other", ["Foil"]],
    ]);
    expect(g.got.map((x) => x.id)).toEqual([4]);
  });
});

describe("a dish's recipe link", () => {
  it("is the first web address in its notes, without trailing punctuation", () => {
    expect(recipeLink("Recipe: https://www.bbcgoodfood.com/recipes/chicken-tacos. Prep the salsa ahead.")).toBe("https://www.bbcgoodfood.com/recipes/chicken-tacos");
    expect(recipeLink("(https://cooking.nytimes.com/recipes/1023)")).toBe("https://cooking.nytimes.com/recipes/1023");
    expect(recipeLink("Grandma's, no link")).toBeNull();
    expect(recipeLink(undefined)).toBeNull();
  });
});

describe("writtenRecipe", () => {
  it("knows a recipe written out from a link or a short note", () => {
    expect(writtenRecipe("Ingredients: 2 cups rice, 1 egg. Fry the rice, add the egg.")).toBe(true);
    expect(writtenRecipe("Dal\n1 cup red lentils\n3 cups water\nSimmer 20 min\nTemper with cumin")).toBe(true);
    expect(writtenRecipe("https://example.com/dal\nIngredients below")).toBe(false);
    expect(writtenRecipe("Leo cooks")).toBe(false);
    expect(writtenRecipe(undefined)).toBe(false);
  });
});

describe("chatRecipe", () => {
  it("reads the home's link to a reply in a bot's chat", () => {
    expect(chatRecipe("Recipe in the chat: oxbot://chat/home-meals/98\nFamily size")).toEqual({ bot: "home-meals", seq: 98 });
    expect(chatRecipe("https://example.com/dal")).toBeNull();
    expect(chatRecipe("2 portions")).toBeNull();
    expect(chatRecipe(undefined)).toBeNull();
  });
});

describe("splitChatRecipe", () => {
  it("takes the chat-recipe line out of the notes", () => {
    expect(splitChatRecipe("Recipe in the chat: oxbot://chat/home-meals/98\nFamily size")).toEqual({ line: "Recipe in the chat: oxbot://chat/home-meals/98", rest: "Family size" });
    expect(splitChatRecipe("2 portions")).toEqual({ line: null, rest: "2 portions" });
    expect(splitChatRecipe(undefined)).toEqual({ line: null, rest: "" });
  });
});
