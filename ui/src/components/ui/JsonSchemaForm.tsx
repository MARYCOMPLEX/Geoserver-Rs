import { useState } from 'react';
import { Eye, EyeOff, FolderOpen, Plus, Trash2 } from 'lucide-react';
import type { JsonSchema, JsonSchemaProperty } from '@/api/types';
import { usePlatform } from '@/platform';
import { Button } from './Button';
import { Input, Textarea } from './Input';
import { Select } from './Select';
import { Switch } from './Switch';
import { cn } from './utils';

export interface JsonSchemaFormProps {
  schema: JsonSchema;
  value: Record<string, unknown>;
  onChange: (next: Record<string, unknown>) => void;
  errors?: Record<string, string>;
  disabled?: boolean;
  className?: string;
}

export function validateJsonSchemaValue(
  schema: JsonSchema,
  value: Record<string, unknown>,
): Record<string, string> {
  const errors: Record<string, string> = {};
  const requiredSet = new Set(schema.required ?? []);

  for (const [key, prop] of Object.entries(schema.properties)) {
    const val = value[key];
    const isEmpty =
      val === undefined ||
      val === null ||
      (typeof val === 'string' && val.trim() === '') ||
      (Array.isArray(val) && val.length === 0);

    if (requiredSet.has(key) && isEmpty) {
      errors[key] = 'Required field';
      continue;
    }

    if (isEmpty) continue;

    if (prop.type === 'number' || prop.type === 'integer') {
      const num = Number(val);
      if (Number.isNaN(num)) {
        errors[key] = 'Must be a valid number';
      } else if (prop.minimum !== undefined && num < prop.minimum) {
        errors[key] = `Minimum value is ${prop.minimum}`;
      } else if (prop.maximum !== undefined && num > prop.maximum) {
        errors[key] = `Maximum value is ${prop.maximum}`;
      }
    }

    if (prop.type === 'string' && typeof val === 'string' && prop.pattern) {
      try {
        if (!new RegExp(prop.pattern).test(val)) {
          errors[key] = `Does not match required pattern (${prop.pattern})`;
        }
      } catch {
        // ignore invalid regex from schema
      }
    }
  }

  return errors;
}

export function buildDefaultValuesFromSchema(schema: JsonSchema): Record<string, unknown> {
  const result: Record<string, unknown> = {};
  for (const [key, prop] of Object.entries(schema.properties)) {
    if (prop.default !== undefined) {
      result[key] = prop.default;
    } else if (prop.type === 'boolean') {
      result[key] = false;
    } else if (prop.type === 'array') {
      result[key] = [];
    } else if (prop.type === 'object' && prop.properties) {
      result[key] = buildDefaultValuesFromSchema({
        type: 'object',
        properties: prop.properties,
        required: prop.required,
      });
    }
  }
  return result;
}

export function JsonSchemaForm({
  schema,
  value,
  onChange,
  errors = {},
  disabled = false,
  className,
}: JsonSchemaFormProps) {
  const platform = usePlatform();
  const [revealedSecrets, setRevealedSecrets] = useState<Record<string, boolean>>({});
  const requiredSet = new Set(schema.required ?? []);

  const setField = (key: string, nextVal: unknown) => {
    onChange({ ...value, [key]: nextVal });
  };

  const renderField = (key: string, prop: JsonSchemaProperty) => {
    const fieldValue = value[key] ?? prop.default;
    const fieldError = errors[key];
    const isRequired = requiredSet.has(key);
    const isDisabled = disabled || Boolean(prop.readOnly);
    const label = prop.title ?? key;

    if (prop.type === 'boolean') {
      return (
        <div
          key={key}
          className="rounded-xl border border-border-subtle bg-bg-panel/60 px-3.5 py-3 transition-colors hover:border-border-default"
        >
          <Switch
            checked={Boolean(fieldValue)}
            disabled={isDisabled}
            label={label}
            description={prop.description}
            onCheckedChange={(checked) => setField(key, checked)}
          />
          {fieldError && <p className="mt-1.5 text-[11px] font-medium text-status-err">{fieldError}</p>}
        </div>
      );
    }

    if (prop.type === 'object' && prop.properties) {
      const nestedSchema: JsonSchema = {
        type: 'object',
        title: label,
        description: prop.description,
        properties: prop.properties,
        required: prop.required,
      };
      const nestedValue =
        fieldValue && typeof fieldValue === 'object' && !Array.isArray(fieldValue)
          ? (fieldValue as Record<string, unknown>)
          : {};
      return (
        <fieldset
          key={key}
          className="rounded-xl border border-border-subtle bg-bg-panel/45 p-4 space-y-3.5 shadow-2xs"
        >
          <legend className="px-2 text-xs font-semibold tracking-tight text-text-primary">
            {label}
          </legend>
          {prop.description && (
            <p className="text-[11px] text-text-muted leading-relaxed -mt-1">{prop.description}</p>
          )}
          <JsonSchemaForm
            schema={nestedSchema}
            value={nestedValue}
            onChange={(nextNested) => setField(key, nextNested)}
            disabled={isDisabled}
          />
        </fieldset>
      );
    }

    if (prop.type === 'array') {
      const arr = Array.isArray(fieldValue) ? (fieldValue as string[]) : [];
      return (
        <div key={key} className="space-y-1.5">
          <label className="block text-xs font-medium text-text-primary">
            {label}
            {isRequired && <span className="text-status-err ml-0.5">*</span>}
          </label>
          {prop.description && (
            <p className="text-[11px] text-text-muted leading-relaxed">{prop.description}</p>
          )}
          <div className="space-y-2 rounded-xl border border-border-subtle bg-bg-panel/40 p-2.5">
            {arr.map((item, idx) => (
              <div key={idx} className="flex items-center gap-1.5">
                <Input
                  value={String(item)}
                  disabled={isDisabled}
                  onChange={(e) => {
                    const next = [...arr];
                    next[idx] = e.target.value;
                    setField(key, next);
                  }}
                />
                <Button
                  size="icon"
                  variant="ghost"
                  disabled={isDisabled}
                  onClick={() => setField(key, arr.filter((_, i) => i !== idx))}
                  aria-label="Remove item"
                  className="text-text-muted hover:text-status-err hover:bg-status-err-soft shrink-0"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </div>
            ))}
            <Button
              size="xs"
              variant="outline"
              disabled={isDisabled}
              leftIcon={<Plus className="h-3 w-3" />}
              onClick={() => setField(key, [...arr, ''])}
            >
              Add item
            </Button>
          </div>
          {fieldError && <p className="text-[11px] font-medium text-status-err">{fieldError}</p>}
        </div>
      );
    }

    if (prop.enum && prop.enum.length > 0) {
      return (
        <div key={key} className="space-y-1.5">
          <label className="block text-xs font-medium text-text-primary">
            {label}
            {isRequired && <span className="text-status-err ml-0.5">*</span>}
          </label>
          <Select
            value={fieldValue !== undefined ? String(fieldValue) : undefined}
            disabled={isDisabled}
            placeholder={prop.placeholder}
            options={prop.enum.map((opt, idx) => ({
              value: String(opt),
              label: prop.enumLabels?.[idx] ?? String(opt),
            }))}
            onValueChange={(v) =>
              setField(key, prop.type === 'number' || prop.type === 'integer' ? Number(v) : v)
            }
          />
          {prop.description && (
            <p className="text-[11px] text-text-muted leading-relaxed">{prop.description}</p>
          )}
          {fieldError && <p className="text-[11px] font-medium text-status-err">{fieldError}</p>}
        </div>
      );
    }

    if (prop.type === 'number' || prop.type === 'integer') {
      return (
        <div key={key} className="space-y-1.5">
          <label className="block text-xs font-medium text-text-primary">
            {label}
            {isRequired && <span className="text-status-err ml-0.5">*</span>}
          </label>
          <Input
            type="number"
            min={prop.minimum}
            max={prop.maximum}
            step={prop.step ?? (prop.type === 'integer' ? 1 : 'any')}
            placeholder={prop.placeholder}
            disabled={isDisabled}
            error={Boolean(fieldError)}
            className="tabular-nums"
            value={fieldValue === undefined || fieldValue === null ? '' : String(fieldValue)}
            onChange={(e) => {
              const raw = e.target.value;
              setField(key, raw === '' ? undefined : Number(raw));
            }}
          />
          {prop.description && (
            <p className="text-[11px] text-text-muted leading-relaxed">{prop.description}</p>
          )}
          {fieldError && <p className="text-[11px] font-medium text-status-err">{fieldError}</p>}
        </div>
      );
    }

    const isSecret = prop.format === 'password' || prop.format === 'secret' || prop.writeOnly;
    const isFilePath = prop.format === 'file-path' || prop.format === 'dir-path';
    const isMultiline = prop.format === 'textarea' || prop.format === 'sql' || prop.format === 'cql2';
    const revealed = Boolean(revealedSecrets[key]);

    return (
      <div key={key} className="space-y-1.5">
        <label className="block text-xs font-medium text-text-primary">
          {label}
          {isRequired && <span className="text-status-err ml-0.5">*</span>}
        </label>
        {isMultiline ? (
          <Textarea
            disabled={isDisabled}
            placeholder={prop.placeholder}
            error={Boolean(fieldError)}
            className={prop.format === 'sql' || prop.format === 'cql2' ? 'font-mono text-xs' : undefined}
            value={fieldValue === undefined || fieldValue === null ? '' : String(fieldValue)}
            onChange={(e) => setField(key, e.target.value)}
          />
        ) : (
          <div className="flex items-center gap-1.5">
            <Input
              type={isSecret && !revealed ? 'password' : 'text'}
              disabled={isDisabled}
              placeholder={prop.placeholder}
              error={Boolean(fieldError)}
              value={fieldValue === undefined || fieldValue === null ? '' : String(fieldValue)}
              onChange={(e) => setField(key, e.target.value)}
              rightElement={
                isSecret ? (
                  <button
                    type="button"
                    aria-label={revealed ? 'Hide secret' : 'Show secret'}
                    onClick={() =>
                      setRevealedSecrets((prev) => ({ ...prev, [key]: !prev[key] }))
                    }
                    className="text-text-muted hover:text-text-primary hover:bg-bg-hover p-1 rounded-md transition-colors cursor-pointer"
                  >
                    {revealed ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                  </button>
                ) : undefined
              }
            />
            {isFilePath && platform.isDesktop() && (
              <Button
                variant="secondary"
                size="icon"
                disabled={isDisabled}
                title="Browse local path"
                onClick={async () => {
                  const res = await platform.openFileDialog({
                    directory: prop.format === 'dir-path',
                    multiple: false,
                    filters: prop.fileFilters,
                  });
                  if (!res.cancelled && res.paths[0]) {
                    setField(key, res.paths[0]);
                  }
                }}
              >
                <FolderOpen className="h-3.5 w-3.5" />
              </Button>
            )}
          </div>
        )}
        {prop.description && (
          <p className="text-[11px] text-text-muted leading-relaxed">{prop.description}</p>
        )}
        {fieldError && <p className="text-[11px] font-medium text-status-err">{fieldError}</p>}
      </div>
    );
  };

  return (
    <div className={cn('space-y-3.5', className)}>
      {Object.entries(schema.properties).map(([key, prop]) => renderField(key, prop))}
    </div>
  );
}
