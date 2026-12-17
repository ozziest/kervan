// A stand-in mail service: keeps an outbox so tests can see what was sent.

export class Mailer {
  private outbox: string[] = [];

  async sendWelcome(email: string) {
    console.info(`sending welcome email to ${email}`);
    this.outbox.push(email);
  }

  sent(): string[] {
    return [...this.outbox];
  }
}
