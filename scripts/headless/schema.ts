/**
 * A small JSON Schema subset for tool arguments: object, string, number, integer, boolean,
 * array; required, enum, minimum/maximum, minItems/maxItems, items, and
 * `additionalProperties: false` on every object, so an unknown argument is refused, never
 * silently dropped.
 */
export type JsonSchema = {
  type: 'object' | 'string' | 'number' | 'integer' | 'boolean' | 'array';
  description?: string;
  properties?: Record<string, JsonSchema>;
  required?: string[];
  additionalProperties?: false;
  enum?: readonly (string | number)[];
  minimum?: number;
  maximum?: number;
  items?: JsonSchema;
  minItems?: number;
  maxItems?: number;
  default?: unknown;
};

export class ArgumentError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ArgumentError';
  }
}

export function validateArguments(schema: JsonSchema, value: unknown, path = 'Argumente'): void {
  switch (schema.type) {
    case 'object': {
      if (value === null || typeof value !== 'object' || Array.isArray(value)) {
        throw new ArgumentError(`${path}: Objekt erwartet`);
      }
      const record = value as Record<string, unknown>;
      const properties = schema.properties ?? {};
      for (const key of schema.required ?? []) {
        if (record[key] === undefined) throw new ArgumentError(`${path}: Pflichtfeld '${key}' fehlt`);
      }
      for (const [key, item] of Object.entries(record)) {
        const sub = properties[key];
        if (!sub) {
          const allowed = Object.keys(properties).sort().join(', ');
          throw new ArgumentError(`${path}: unbekanntes Feld '${key}'. Erlaubt sind: ${allowed}`);
        }
        if (item !== undefined) validateArguments(sub, item, `${path}.${key}`);
      }
      return;
    }
    case 'string':
      if (typeof value !== 'string') throw new ArgumentError(`${path}: Text erwartet`);
      break;
    case 'boolean':
      if (typeof value !== 'boolean') throw new ArgumentError(`${path}: true oder false erwartet`);
      return;
    case 'number':
    case 'integer':
      if (typeof value !== 'number' || !Number.isFinite(value)) throw new ArgumentError(`${path}: Zahl erwartet`);
      if (schema.type === 'integer' && !Number.isInteger(value)) throw new ArgumentError(`${path}: ganze Zahl erwartet`);
      if (schema.minimum !== undefined && value < schema.minimum) throw new ArgumentError(`${path}: mindestens ${schema.minimum}`);
      if (schema.maximum !== undefined && value > schema.maximum) throw new ArgumentError(`${path}: höchstens ${schema.maximum}`);
      break;
    case 'array': {
      if (!Array.isArray(value)) throw new ArgumentError(`${path}: Liste erwartet`);
      if (schema.minItems !== undefined && value.length < schema.minItems) {
        throw new ArgumentError(`${path}: mindestens ${schema.minItems} Einträge`);
      }
      if (schema.maxItems !== undefined && value.length > schema.maxItems) {
        throw new ArgumentError(`${path}: höchstens ${schema.maxItems} Einträge`);
      }
      if (schema.items) value.forEach((item, i) => validateArguments(schema.items!, item, `${path}[${i}]`));
      return;
    }
  }
  if (schema.enum && !schema.enum.includes(value as string | number)) {
    throw new ArgumentError(`${path}: erlaubt sind ${schema.enum.join(', ')}`);
  }
}

/** Shorthands for the tool definitions. */
export const S = {
  obj(properties: Record<string, JsonSchema>, required: string[] = []): JsonSchema {
    return { type: 'object', properties, required, additionalProperties: false };
  },
  str(description: string, extra: Partial<JsonSchema> = {}): JsonSchema {
    return { type: 'string', description, ...extra };
  },
  num(description: string, extra: Partial<JsonSchema> = {}): JsonSchema {
    return { type: 'number', description, ...extra };
  },
  int(description: string, extra: Partial<JsonSchema> = {}): JsonSchema {
    return { type: 'integer', description, ...extra };
  },
  bool(description: string): JsonSchema {
    return { type: 'boolean', description };
  },
  vec3(description: string): JsonSchema {
    return { type: 'array', description, items: { type: 'number' }, minItems: 3, maxItems: 3 };
  },
};
