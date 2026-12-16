/**
 * @jest-environment jsdom
 */
import "@testing-library/jest-dom";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { PostForm } from "./PostForm";
import { POST_MAX_CHARS } from "@/lib/validate";

const type = (value: string) =>
  fireEvent.change(screen.getByRole("textbox"), { target: { value } });
const submit = () => fireEvent.submit(screen.getByRole("form", { name: "Create post" }));

describe("PostForm", () => {
  it("shows an error and does not submit an empty post", () => {
    const onSubmit = jest.fn();
    render(<PostForm onSubmit={onSubmit} />);
    submit();
    expect(screen.getByRole("alert")).toHaveTextContent("cannot be empty");
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("disables the button over the character limit", () => {
    render(<PostForm onSubmit={jest.fn()} />);
    type("a".repeat(POST_MAX_CHARS + 1));
    expect(screen.getByRole("button")).toBeDisabled();
  });

  it("shows progress while submitting, then clears the field", async () => {
    let finish: () => void = () => {};
    const onSubmit = jest.fn(() => new Promise<void>((resolve) => (finish = resolve)));
    render(<PostForm onSubmit={onSubmit} />);
    type("hello");
    submit();
    expect(screen.getByRole("button")).toHaveTextContent("Posting");
    expect(screen.getByRole("textbox")).toBeDisabled();
    finish();
    await waitFor(() => expect(screen.getByRole("textbox")).toHaveValue(""));
    expect(onSubmit).toHaveBeenCalledWith("hello");
  });

  it("respects the disabled prop", () => {
    render(<PostForm onSubmit={jest.fn()} disabled />);
    expect(screen.getByRole("textbox")).toBeDisabled();
    expect(screen.getByRole("button")).toBeDisabled();
  });
});
