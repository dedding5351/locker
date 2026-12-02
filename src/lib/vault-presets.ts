import type { LayoutPreset } from "./types";

export const PRESET_TEMPLATES: Record<
  Exclude<LayoutPreset, "custom">,
  string
> = {
  term_course_category: "{term}/{course_code} - {course_name}/{category}",
  course_module: "{course_code} - {course_name}/{module}",
  term_course_flat: "{term}/{course_code} - {course_name}",
};
