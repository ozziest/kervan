/**
 * The `where` methods, shared by a query and a group inside it. Every method returns a new
 * object: a query can be kept and extended without changing it.
 */

import { add, condition, group, type Join, type Node } from "./filter.ts";
import type { FieldsWith, FilterKey, FilterSpec, Operator, OperatorsOf, ValueFor, ValueOf } from "./spec.ts";

/** A group's contents: `.where(q => q.where(..).orWhere(..))`. */
export type GroupFn<F extends FilterSpec> = (group: Where<F>) => Where<F>;

export class Where<F extends FilterSpec> {
  /** The conditions of this level. */
  readonly nodes: readonly Node[];

  constructor(nodes: readonly Node[] = []) {
    this.nodes = nodes;
  }

  /** A copy with other conditions; a query overrides it to keep its other settings. */
  protected withNodes(nodes: readonly Node[]): this {
    return new Where<F>(nodes) as this;
  }

  /** `field = value`, `field <op> value`, or a group in parentheses; joined with AND. */
  where<K extends FieldsWith<F, "=">>(field: K, value: ValueOf<F, K, "=">): this;
  where<K extends keyof F & string, O extends OperatorsOf<F, K>>(
    field: K,
    operator: O,
    value: ValueFor<O, ValueOf<F, K, O>>,
  ): this;
  where(group: GroupFn<F>): this;
  where(...args: unknown[]): this {
    return this.apply("and", args);
  }

  /** Like `where`, joined with OR. */
  orWhere<K extends FieldsWith<F, "=">>(field: K, value: ValueOf<F, K, "=">): this;
  orWhere<K extends keyof F & string, O extends OperatorsOf<F, K>>(
    field: K,
    operator: O,
    value: ValueFor<O, ValueOf<F, K, O>>,
  ): this;
  orWhere(group: GroupFn<F>): this;
  orWhere(...args: unknown[]): this {
    return this.apply("or", args);
  }

  whereNot<K extends FieldsWith<F, "<>">>(field: K, value: ValueOf<F, K, "<>">): this {
    return this.push("and", field, "<>", value);
  }
  orWhereNot<K extends FieldsWith<F, "<>">>(field: K, value: ValueOf<F, K, "<>">): this {
    return this.push("or", field, "<>", value);
  }

  /** `*` is the wildcard: `"*rust*"`. `%` and `_` match themselves. */
  whereLike<K extends FieldsWith<F, "like">>(field: K, pattern: string): this {
    return this.push("and", field, "like", pattern);
  }
  orWhereLike<K extends FieldsWith<F, "like">>(field: K, pattern: string): this {
    return this.push("or", field, "like", pattern);
  }
  whereNotLike<K extends FieldsWith<F, "notLike">>(field: K, pattern: string): this {
    return this.push("and", field, "notLike", pattern);
  }
  orWhereNotLike<K extends FieldsWith<F, "notLike">>(field: K, pattern: string): this {
    return this.push("or", field, "notLike", pattern);
  }

  /** Case-insensitive like (not on SQLite). */
  whereILike<K extends FieldsWith<F, "iLike">>(field: K, pattern: string): this {
    return this.push("and", field, "iLike", pattern);
  }
  orWhereILike<K extends FieldsWith<F, "iLike">>(field: K, pattern: string): this {
    return this.push("or", field, "iLike", pattern);
  }
  whereNotILike<K extends FieldsWith<F, "notILike">>(field: K, pattern: string): this {
    return this.push("and", field, "notILike", pattern);
  }
  orWhereNotILike<K extends FieldsWith<F, "notILike">>(field: K, pattern: string): this {
    return this.push("or", field, "notILike", pattern);
  }

  /** 1 to 100 values. */
  whereIn<K extends FieldsWith<F, "in">>(field: K, values: readonly ValueOf<F, K, "in">[]): this {
    return this.push("and", field, "in", values);
  }
  orWhereIn<K extends FieldsWith<F, "in">>(field: K, values: readonly ValueOf<F, K, "in">[]): this {
    return this.push("or", field, "in", values);
  }
  whereNotIn<K extends FieldsWith<F, "notIn">>(field: K, values: readonly ValueOf<F, K, "notIn">[]): this {
    return this.push("and", field, "notIn", values);
  }
  orWhereNotIn<K extends FieldsWith<F, "notIn">>(field: K, values: readonly ValueOf<F, K, "notIn">[]): this {
    return this.push("or", field, "notIn", values);
  }

  whereBetween<K extends FieldsWith<F, "between">>(
    field: K,
    from: ValueOf<F, K, "between">,
    to: ValueOf<F, K, "between">,
  ): this {
    return this.push("and", field, "between", [from, to]);
  }
  orWhereBetween<K extends FieldsWith<F, "between">>(
    field: K,
    from: ValueOf<F, K, "between">,
    to: ValueOf<F, K, "between">,
  ): this {
    return this.push("or", field, "between", [from, to]);
  }
  whereNotBetween<K extends FieldsWith<F, "notBetween">>(
    field: K,
    from: ValueOf<F, K, "notBetween">,
    to: ValueOf<F, K, "notBetween">,
  ): this {
    return this.push("and", field, "notBetween", [from, to]);
  }
  orWhereNotBetween<K extends FieldsWith<F, "notBetween">>(
    field: K,
    from: ValueOf<F, K, "notBetween">,
    to: ValueOf<F, K, "notBetween">,
  ): this {
    return this.push("or", field, "notBetween", [from, to]);
  }

  whereNull<K extends FieldsWith<F, "null">>(field: K): this {
    return this.push("and", field, "null", null);
  }
  orWhereNull<K extends FieldsWith<F, "null">>(field: K): this {
    return this.push("or", field, "null", null);
  }
  whereNotNull<K extends FieldsWith<F, "notNull">>(field: K): this {
    return this.push("and", field, "notNull", null);
  }
  orWhereNotNull<K extends FieldsWith<F, "notNull">>(field: K): this {
    return this.push("or", field, "notNull", null);
  }

  private apply(join: Join, args: unknown[]): this {
    const [first, second, third] = args;
    if (typeof first === "function") {
      const inner = (first as GroupFn<F>)(new Where<F>());
      if (!(inner instanceof Where)) {
        throw new TypeError("A where group function must return the group it was given (q => q.where(..)).");
      }
      return this.withNodes(add(this.nodes, group(join, inner.nodes)));
    }
    if (args.length === 2) {
      return this.push(join, first as string, "=", second);
    }
    if (args.length === 3) {
      return this.push(join, first as string, second as Operator, third);
    }
    throw new TypeError("where takes (field, value), (field, operator, value) or (group => group).");
  }

  private push(join: Join, field: string, op: FilterKey, value: unknown): this {
    return this.withNodes(add(this.nodes, condition(join, field, op, value)));
  }
}
