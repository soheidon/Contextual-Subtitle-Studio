import type { Character, UnresolvedTerm } from "../types";
import { TITLE_PREFIXES } from "./unresolvedPostprocess";

const HONORIFIC_PATTERN_TITLES = new Set([
  "lord",
  "lady",
  "madam",
  "official",
  "chief steward",
  "envoy",
  "general",
  "minister",
  "commander",
  "deputy general",
  "imperial physician",
  "physician",
  "eunuch",
  "young master",
]);

/** Strip a title prefix from text. Returns {title, namePart} or null. */
export function stripTitlePrefix(
  text: string,
): { title: string; namePart: string } | null {
  const lower = text.toLowerCase();
  for (const prefix of TITLE_PREFIXES) {
    const prefixLower = prefix.toLowerCase();
    if (lower.startsWith(prefixLower + " ")) {
      return {
        title: prefix,
        namePart: text.slice(prefix.length + 1).trim(),
      };
    }
  }
  return null;
}

/** Match a name part to a character.
 *  Order: english_name full → aliases full → chinese_name full →
 *         japanese_name full → surname match (only if exactly 1 character matches).
 *  Returns null if no match or ambiguous. */
export function matchNameToCharacter(
  namePart: string,
  characters: Character[],
): Character | null {
  const trimmed = namePart.trim();
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();

  // 1) english_name full
  for (const ch of characters) {
    if (ch.english_name.toLowerCase() === lower) return ch;
  }
  // 2) aliases full
  for (const ch of characters) {
    if (ch.aliases.some((a) => a.toLowerCase() === lower)) return ch;
  }
  // 3) chinese_name full
  for (const ch of characters) {
    if (ch.chinese_name?.toLowerCase() === lower) return ch;
  }
  // 4) japanese_name full
  for (const ch of characters) {
    if (ch.japanese_name.toLowerCase() === lower) return ch;
  }
  // 5) surname match (first word of english_name)
  const surnameMatches = characters.filter((ch) => {
    const surname = ch.english_name.split(" ")[0];
    return surname.toLowerCase() === lower;
  });
  if (surnameMatches.length === 1) return surnameMatches[0];

  return null;
}

/** Classify a titled_person entity into honorific or title_full.
 *  Only called when entity_type is "titled_person". */
export function classifyTitledPerson(
  term: UnresolvedTerm,
  characters: Character[],
): UnresolvedTerm {
  const stripped = stripTitlePrefix(term.source_text);
  if (!stripped) return term;

  const matched = matchNameToCharacter(stripped.namePart, characters);
  if (!matched) return term;

  const titleLower = stripped.title.toLowerCase();
  const nameLower = stripped.namePart.toLowerCase();

  if (HONORIFIC_PATTERN_TITLES.has(titleLower)) {
    // Check if namePart is surname-only or full-name match
    const surname = matched.english_name.split(" ")[0].toLowerCase();
    if (nameLower === surname) {
      return {
        ...term,
        entity_type: "honorific",
        reversed_character_id: matched.id,
      };
    }
    // Full name match under honorific-pattern title → title_full
    return {
      ...term,
      entity_type: "title_full",
      reversed_character_id: matched.id,
    };
  }

  // Other titles (Prince, Princess, etc.) → title_full regardless
  return {
    ...term,
    entity_type: "title_full",
    reversed_character_id: matched.id,
  };
}

/** Detect whether an alias_candidate term matches a known character.
 *  Runs independently for all alias_candidate terms. */
export function detectCharacterAlias(
  term: UnresolvedTerm,
  characters: Character[],
): UnresolvedTerm {
  if (term.term_type !== "alias_candidate") return term;

  const matched = matchNameToCharacter(term.source_text, characters);
  if (!matched) return term;

  return {
    ...term,
    entity_type: "character_alias",
    reversed_character_id: matched.id,
  };
}
