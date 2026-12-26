export interface ThemeSwatches {
  canvas: string;
  surface: string;
  text: string;
  brand: string;
  accent: string;
}

export interface ThemeSpec {
  id: string;
  label: string;
  colorScheme: 'dark' | 'light';
  isDefault: boolean;
  attribute: string;
  className: string;
  swatches: ThemeSwatches;
  tokens: Record<string, string>;
}

export declare const project: string;
export declare const defaultTheme: string;
export declare const themes: ThemeSpec[];
