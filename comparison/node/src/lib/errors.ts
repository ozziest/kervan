// Errors a handler throws; the app's error handler turns them into JSON responses.

export class HttpError extends Error {
  constructor(
    public status: number,
    message: string,
    public headers: Record<string, string> = {},
  ) {
    super(message);
  }

  body(): unknown {
    return { error: this.message };
  }
}

/** 400 with messages per field: `{"errors": {"email": ["..."]}}`. */
export class ValidationError extends HttpError {
  constructor(public errors: Record<string, string[]>) {
    super(400, 'Validation failed');
  }

  body(): unknown {
    return { errors: this.errors };
  }
}

export const badRequest = (message: string) => new HttpError(400, message);
export const notFound = (table: string) => new HttpError(404, `The item is not found on ${table}.`);
export const unauthorized = () => new HttpError(401, 'Unauthorized');
