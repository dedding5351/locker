import { describe, expect, it } from "vitest";
import {
  extractEmbeddedTermFromTitle,
  formatCourseTerm,
  formatTermName,
  formatTermTooltip,
  groupCoursesByTerm,
  parseTerm,
  resolveCourseParsedTerm,
} from "../lib/term";

describe("parseTerm & formatTermName", () => {
  it("parses explicit season + year variants in either order", () => {
    expect(formatTermName("Fall 2025", "season_year")).toBe("Fall 2025");
    expect(formatTermName("2025 Fall", "season_year")).toBe("Fall 2025");
    expect(formatTermName("Autumn 2025", "season_year")).toBe("Fall 2025");
    expect(formatTermName("Spring Semester 2026", "season_year")).toBe(
      "Spring 2026",
    );
    expect(formatTermName("Winter Quarter 2026", "season_year")).toBe(
      "Winter 2026",
    );
    expect(formatTermName("Summer I 2026", "season_year")).toBe("Summer 2026");
    expect(formatTermName("Fall '25", "season_year")).toBe("Fall 2025");
    expect(formatTermName("Spring ’26", "season_year")).toBe("Spring 2026");
    expect(formatTermName("2024_Autumn", "season_year")).toBe("Fall 2024");
  });

  it("resolves academic year ranges to the correct calendar year per season", () => {
    expect(formatTermName("2025-2026 Fall", "season_year")).toBe("Fall 2025");
    expect(formatTermName("2025-2026 Spring", "season_year")).toBe(
      "Spring 2026",
    );
    expect(formatTermName("2025/26 Winter", "season_year")).toBe("Winter 2026");
    expect(formatTermName("2025-26 Summer", "season_year")).toBe("Summer 2026");
    expect(formatTermName("AY25-26 Fall", "season_year")).toBe("Fall 2025");
    expect(formatTermName("AY25-26 Spring", "season_year")).toBe("Spring 2026");
  });

  it("parses compact registrar short codes", () => {
    expect(formatTermName("FA25", "season_year")).toBe("Fall 2025");
    expect(formatTermName("SP26", "season_year")).toBe("Spring 2026");
    expect(formatTermName("SU26", "season_year")).toBe("Summer 2026");
    expect(formatTermName("WI26", "season_year")).toBe("Winter 2026");
    expect(formatTermName("25FA", "season_year")).toBe("Fall 2025");
    expect(formatTermName("2026SP", "season_year")).toBe("Spring 2026");
    expect(formatTermName("F25", "season_year")).toBe("Fall 2025");
    expect(formatTermName("26W", "season_year")).toBe("Winter 2026");
    expect(formatTermName("2025-26 FA", "season_year")).toBe("Fall 2025");
    expect(
      formatTermName("26S", "season_year", {
        termStartAt: "2026-06-08T00:00:00Z",
      }),
    ).toBe("Summer 2026");
  });

  it("uses Canvas term/course dates to disambiguate numeric codes like 2026.04", () => {
    // School A: 2026.04 = Term 4 of 2026 (Fall)
    const fallParsed = parseTerm("2026.04", {
      termStartAt: "2026-08-24T00:00:00Z",
      termEndAt: "2026-12-18T00:00:00Z",
    });
    expect(fallParsed?.season).toBe("fall");
    expect(fallParsed?.year).toBe(2026);
    expect(fallParsed?.source).toBe("date");
    expect(
      formatTermName("2026.04", "season_year", {
        termStartAt: "2026-08-24T00:00:00Z",
      }),
    ).toBe("Fall 2026");

    // School B: 2026.04 = April 2026 (Spring Quarter)
    expect(
      formatTermName("2026.04", "season_year", {
        termStartAt: "2026-03-30T00:00:00Z",
        termEndAt: "2026-06-15T00:00:00Z",
      }),
    ).toBe("Spring 2026");

    // Early-publish Spring semester opening late December
    expect(
      formatTermName("202610", "season_year", {
        termStartAt: "2025-12-28T00:00:00Z",
        termEndAt: "2026-05-12T00:00:00Z",
      }),
    ).toBe("Spring 2026");

    // Quarter-system Winter term (Jan - Mar)
    expect(
      formatTermName("2026.01", "season_year", {
        termStartAt: "2026-01-05T00:00:00Z",
        termEndAt: "2026-03-20T00:00:00Z",
      }),
    ).toBe("Winter 2026");

    // PeopleSoft / opaque term codes with dates
    expect(
      formatTermName("2264", "season_year", {
        startAt: "2026-09-01T00:00:00Z",
      }),
    ).toBe("Fall 2026");
    expect(
      formatTermName("2025-26 Term 2", "season_year", {
        termStartAt: "2026-01-19T00:00:00Z",
        termEndAt: "2026-05-08T00:00:00Z",
      }),
    ).toBe("Spring 2026");
  });

  it("falls back to sensible numeric conventions when Canvas omits dates", () => {
    expect(formatTermName("2026.04", "season_year")).toBe("Spring 2026");
    expect(formatTermName("2026.09", "season_year")).toBe("Fall 2026");
    expect(formatTermName("2026.01", "season_year")).toBe("Winter 2026");
    expect(formatTermName("2026-07", "season_year")).toBe("Summer 2026");
    expect(formatTermName("202609", "season_year")).toBe("Fall 2026");
    expect(formatTermName("202610", "season_year")).toBe("Fall 2026");
    expect(formatTermName("202620", "season_year")).toBe("Summer 2026");
    expect(formatTermName("202640", "season_year")).toBe("Winter 2026");
    expect(formatTermName("202580", "season_year")).toBe("Fall 2025");
    expect(formatTermName("2026 Q4", "season_year")).toBe("Fall 2026");
    expect(formatTermName("Q2 2026", "season_year")).toBe("Spring 2026");
    expect(formatTermName("2268", "season_year")).toBe("Fall 2026");
  });

  it("formats across all four TermDisplayStyle options", () => {
    const dates = { termStartAt: "2026-08-25T00:00:00Z" };
    expect(formatTermName("2026.04", "season_year", dates)).toBe("Fall 2026");
    expect(formatTermName("2026.04", "year_season", dates)).toBe("2026 Fall");
    expect(formatTermName("2026.04", "short_code", dates)).toBe("FA26");
    expect(formatTermName("2026.04", "original", dates)).toBe("2026.04");
  });

  it("preserves non-academic and unrecognized terms without mislabeling", () => {
    expect(
      formatTermName("Default Term", "season_year", {
        startAt: "2026-09-01T00:00:00Z",
      }),
    ).toBe("Default Term");
    expect(formatTermName("Orientation", "season_year")).toBe("Orientation");
    expect(formatTermName("Ongoing", "season_year")).toBe("Ongoing");
    expect(formatTermName("Undated", "season_year")).toBe("Undated");
    expect(formatTermName("", "season_year")).toBe("Undated");
  });
});

describe("groupCoursesByTerm", () => {
  it("sorts chronologically newest-first, merges matching cross-school terms, and shares term dates", () => {
    const courses = [
      {
        id: 1,
        institutionId: "inst-a",
        termId: 10,
        termName: "2025 Spring",
        startAt: "2025-01-20T00:00:00Z",
      },
      {
        id: 2,
        institutionId: "inst-a",
        termId: 11,
        termName: "2025 Fall",
        startAt: "2025-09-01T00:00:00Z",
      },
      {
        id: 3,
        institutionId: "inst-b",
        termId: 99,
        termName: "2025.04",
        termStartAt: "2025-08-28T00:00:00Z",
      },
      {
        // Sibling in same numeric term without individual dates -> inherits from course 3
        id: 4,
        institutionId: "inst-b",
        termId: 99,
        termName: "2025.04",
        startAt: null,
      },
      {
        id: 5,
        institutionId: "inst-a",
        termId: null,
        termName: "Undated",
        startAt: null,
      },
      {
        id: 6,
        institutionId: "inst-a",
        termId: 12,
        termName: "Default Term",
        startAt: null,
      },
    ];

    const groups = groupCoursesByTerm(courses, "season_year");
    expect(groups.map((g) => g.label)).toEqual([
      "Fall 2025",
      "Spring 2025",
      "Default Term",
      "Undated",
    ]);

    // Fall 2025 merged both "2025 Fall" and "2025.04" (courses 2, 3, and 4)
    expect(groups[0].courses.map((c) => c.id)).toEqual([2, 3, 4]);
    expect(groups[0].rawNames).toEqual(["2025 Fall", "2025.04"]);
    expect(formatTermTooltip(groups[0].label, groups[0].rawNames)).toBe(
      "Canvas term: 2025 Fall, 2025.04",
    );

    // Original style preserves exact school names while still sorting chronologically
    const originalGroups = groupCoursesByTerm(courses, "original");
    expect(originalGroups.map((g) => g.label)).toEqual([
      "2025 Fall",
      "2025.04",
      "2025 Spring",
      "Default Term",
      "Undated",
    ]);
  });

  it("disambiguates numeric quarter codes like 2026.04 using embedded course title tokens when Canvas omits dates", () => {
    const quarterCourses = [
      {
        id: 1,
        institutionId: "northstate",
        termId: 202604,
        termName: "2026.04",
        courseCode: "BUSN 30100 01,02,03 Organizational Strategy",
        name: "BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
        startAt: null,
        termStartAt: null,
      },
      {
        id: 2,
        institutionId: "northstate",
        termId: 202604,
        termName: "2026.04",
        courseCode: "BUSN 40200 01,02,03 Applied AI Foundations",
        name: "BUSN 40200 01,02,03 (Autumn 2026) Applied AI Foundations",
        startAt: null,
        termStartAt: null,
      },
    ];

    expect(formatCourseTerm(quarterCourses[0], "season_year")).toBe(
      "Fall 2026",
    );
    expect(formatCourseTerm(quarterCourses[0], "year_season")).toBe(
      "2026 Fall",
    );
    expect(formatCourseTerm(quarterCourses[0], "short_code")).toBe("FA26");
    expect(formatCourseTerm(quarterCourses[0], "original")).toBe("2026.04");

    const groups = groupCoursesByTerm(quarterCourses, "season_year");
    expect(groups).toHaveLength(1);
    expect(groups[0].label).toBe("Fall 2026");
    expect(groups[0].rawNames).toEqual(["2026.04"]);
    expect(groups[0].isStandardized).toBe(true);
    expect(formatTermTooltip(groups[0].label, groups[0].rawNames)).toBe(
      "Canvas term: 2026.04",
    );
  });

  it("never false-matches 4-digit course numbers without an explicit season word", () => {
    expect(extractEmbeddedTermFromTitle("HIST 2024")).toBeNull();
    expect(extractEmbeddedTermFromTitle("CS 2026")).toBeNull();
    expect(extractEmbeddedTermFromTitle("Modern History")).toBeNull();
    expect(extractEmbeddedTermFromTitle("Summary 2026")).toBeNull();
    expect(extractEmbeddedTermFromTitle("CS 101 (Fall 01)")).toBeNull();

    const undatedHistory = {
      id: 99,
      termName: "Undated",
      courseCode: "HIST 2024",
      name: "Modern History",
      startAt: null,
    };
    expect(resolveCourseParsedTerm(undatedHistory)).toBeNull();
    expect(formatCourseTerm(undatedHistory, "season_year")).toBe("Undated");
    expect(groupCoursesByTerm([undatedHistory], "season_year")[0].label).toBe(
      "Undated",
    );
  });

  it("extracts explicit embedded season+year formats and keeps Canvas dates authoritative when present", () => {
    expect(extractEmbeddedTermFromTitle("Seminar [Spring 2024]")).toMatchObject(
      { year: 2024, season: "spring", sortKey: 20242 },
    );
    expect(extractEmbeddedTermFromTitle("Systems - Winter 2026")).toMatchObject(
      { year: 2026, season: "winter", sortKey: 20261 },
    );
    expect(extractEmbeddedTermFromTitle("Ethics (Fall '25)")).toMatchObject({
      year: 2025,
      season: "fall",
      sortKey: 20254,
    });
    expect(extractEmbeddedTermFromTitle("Ethics (Aut ’26)")).toMatchObject({
      year: 2026,
      season: "fall",
      sortKey: 20264,
    });
    expect(
      extractEmbeddedTermFromTitle("Spring 2011: Revolutions (Autumn 2026)"),
    ).toMatchObject({ year: 2026, season: "fall", sortKey: 20264 });

    // When Canvas provides authoritative term dates (source === "date"), title tokens do not override them
    const datedSpringCourse = {
      termName: "2026.04",
      termStartAt: "2026-03-30T00:00:00Z",
      termEndAt: "2026-06-15T00:00:00Z",
      name: "Retrospective on (Fall 2025) Markets",
    };
    expect(formatCourseTerm(datedSpringCourse, "season_year")).toBe(
      "Spring 2026",
    );

    // Large year mismatch (> 1 year from numeric code) does not override numeric term
    const mismatchedYear = {
      termName: "2026.04",
      name: "Case Study (Fall 2019)",
    };
    expect(formatCourseTerm(mismatchedYear, "season_year")).toBe("Spring 2026");
  });
});
